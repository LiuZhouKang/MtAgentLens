// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Hermetic HTTP/2 / gRPC capture fixtures (ADR-0024).
//!
//! No socket, no TLS, no root: a real `h2` client and server are run against an
//! in-memory duplex while both write directions are recorded. The recorded
//! plaintext is exactly what an `SSL_read`/`SSL_write` uprobe would deliver, and
//! is replayed as `ssl` capture events through the analyzer chain.
//!
//! Covered: single stream, multiplexed streams, CONTINUATION + HPACK dynamic
//! table reuse, SSE over H2, gRPC unary/streaming/trailers, RST_STREAM, split
//! frames and hostile frames, plus the HTTP/1.x regression.

use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures::StreamExt;
use mtagentlens::framework::analyzers::http2::Http2Parser;
use mtagentlens::framework::analyzers::{Analyzer, HTTPParser, SSEProcessor};
use mtagentlens::framework::core::Event;
use mtagentlens::framework::runners::common::AnalyzerProcessor;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    ClientToServer,
    ServerToClient,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Records one endpoint's writes into a shared, ordered log.
struct Recorder {
    inner: DuplexStream,
    log: Arc<Mutex<Vec<(Direction, Vec<u8>)>>>,
    write_direction: Direction,
}

impl AsyncRead for Recorder {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Recorder {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let written = match Pin::new(&mut self.inner).poll_write(cx, buf) {
            Poll::Ready(Ok(written)) => written,
            other => return other,
        };
        if written > 0 {
            lock(&self.log).push((self.write_direction, buf[..written].to_vec()));
        }
        Poll::Ready(Ok(written))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

type Recorded = Arc<Mutex<Vec<(Direction, Vec<u8>)>>>;

async fn record_session<F, Fut>(script: F) -> Vec<(Direction, Vec<u8>)>
where
    F: FnOnce(h2::client::SendRequest<bytes::Bytes>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let log: Recorded = Arc::new(Mutex::new(Vec::new()));
    let (client, server) = tokio::io::duplex(1 << 20);
    let client_io = Recorder {
        inner: client,
        log: Arc::clone(&log),
        write_direction: Direction::ClientToServer,
    };
    let server_io = Recorder {
        inner: server,
        log: Arc::clone(&log),
        write_direction: Direction::ServerToClient,
    };

    let server_task = tokio::spawn(async move {
        let mut conn = h2::server::Builder::new()
            .max_frame_size(1 << 20)
            .max_header_list_size(1 << 20)
            .handshake(server_io)
            .await
            .expect("server handshake");
        while let Some(request) = conn.accept().await {
            let Ok((request, mut respond)) = request else {
                break;
            };
            let path = request.uri().path().to_string();
            let is_grpc = request
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.starts_with("application/grpc"));
            let mut recv = request.into_body();
            let mut body = Vec::new();
            while let Some(chunk) = recv.data().await {
                match chunk {
                    Ok(chunk) => {
                        let _ = recv.flow_control().release_capacity(chunk.len());
                        body.extend_from_slice(&chunk);
                    }
                    Err(_) => break,
                }
            }
            serve(&path, is_grpc, &body, &mut respond).await;
        }
    });

    let client_task = tokio::spawn(async move {
        let (send_request, connection) = h2::client::handshake(client_io)
            .await
            .expect("client handshake");
        let driver = tokio::spawn(async move {
            let _ = connection.await;
        });
        script(send_request).await;
        driver.abort();
    });

    let _ = client_task.await;
    server_task.abort();
    lock(&log).clone()
}

async fn serve(
    path: &str,
    is_grpc: bool,
    request_body: &[u8],
    respond: &mut h2::server::SendResponse<bytes::Bytes>,
) {
    if is_grpc {
        let response = http::Response::builder()
            .status(200)
            .header("content-type", "application/grpc+proto")
            .body(())
            .unwrap();
        let mut send = respond.send_response(response, false).unwrap();
        // Two Length-Prefixed-Messages, the second split across DATA frames.
        // Message 1: flag + len(5) + "hello" in one DATA frame.
        let mut first = vec![0u8];
        first.extend_from_slice(&5u32.to_be_bytes());
        first.extend_from_slice(b"hello");
        let _ = send.send_data(bytes::Bytes::from(first), false);
        // Message 2: flag + len(4) + "wor" in one DATA frame, payload tail "ld"
        // in the next one, so a Length-Prefixed-Message spans DATA frames.
        let mut second = vec![0u8];
        second.extend_from_slice(&4u32.to_be_bytes());
        second.extend_from_slice(b"wor");
        let _ = send.send_data(bytes::Bytes::from(second), false);
        let _ = send.send_data(bytes::Bytes::from_static(b"ld"), false);
        let trailers = http::HeaderMap::from_iter([
            (
                http::header::HeaderName::from_static("grpc-status"),
                http::HeaderValue::from_static("0"),
            ),
            (
                http::header::HeaderName::from_static("grpc-message"),
                http::HeaderValue::from_static("ok"),
            ),
        ]);
        let _ = send.send_trailers(trailers);
        return;
    }
    match path {
        // Anthropic-shaped non-streaming response: proves the H2 facts reach the
        // same CallObservation metadata path as HTTP/1.x.
        "/v1/messages" => {
            let response = http::Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(())
                .unwrap();
            let Ok(mut send) = respond.send_response(response, false) else {
                return;
            };
            let body = bytes::Bytes::from_static(
                br#"{"id":"msg_1","type":"message","role":"assistant","model":"claude-test","content":[{"type":"text","text":"hi"}],"stop_reason":"end_turn","usage":{"input_tokens":3,"output_tokens":2}}"#,
            );
            let _ = send.send_data(body, true);
        }
        "/json" => {
            let response = http::Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(())
                .unwrap();
            let Ok(mut send) = respond.send_response(response, false) else {
                return;
            };
            let body = bytes::Bytes::from(format!(
                "{{\"echo\":{}}}",
                String::from_utf8_lossy(request_body)
            ));
            let _ = send.send_data(body, true);
        }
        "/sse" => {
            let response = http::Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(())
                .unwrap();
            let Ok(mut send) = respond.send_response(response, false) else {
                return;
            };
            for frame in [
                "event: message_start\ndata: {\"type\":\"message_start\"}\n\n",
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"hi\"}}\n\n",
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
            ] {
                send.send_data(bytes::Bytes::from_static(frame.as_bytes()), false)
                    .unwrap();
            }
            send.send_data(bytes::Bytes::new(), true).unwrap();
        }
        "/big-headers" => {
            let large = "x".repeat(20_000);
            let response = http::Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .header("x-large-response", large)
                .body(())
                .unwrap();
            let mut send = respond.send_response(response, false).unwrap();
            send.send_data(bytes::Bytes::from_static(b"{}"), true)
                .unwrap();
        }
        "/reset" => {
            // Never respond; the client resets the stream.
        }
        "/slow" => {
            // Respond late so the RST arrives after the request body ended.
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            let response = http::Response::builder().status(200).body(()).unwrap();
            let _ = respond.send_response(response, true);
        }
        _ => {
            let response = http::Response::builder().status(404).body(()).unwrap();
            let _ = respond.send_response(response, true);
        }
    }
}

fn ssl_event(function: &str, bytes: &[u8], timestamp: u64) -> Event {
    Event::new_with_timestamp(
        timestamp,
        "ssl".to_string(),
        7,
        "node".to_string(),
        json!({
            "function": function,
            "pid": 7,
            "tid": 3,
            "ssl_ptr": 9001,
            "buf_size": bytes.len(),
            "len": bytes.len(),
            "data": String::from_utf8_lossy(bytes),
            "data_b64": BASE64.encode(bytes),
            "start_time_ns": 1,
        }),
    )
}

fn recorded_events(chunks: Vec<(Direction, Vec<u8>)>) -> Vec<Event> {
    chunks
        .into_iter()
        .enumerate()
        .map(|(index, (direction, bytes))| match direction {
            Direction::ClientToServer => ssl_event("WRITE/SEND", &bytes, index as u64 + 1),
            Direction::ServerToClient => ssl_event("READ/RECV", &bytes, index as u64 + 1),
        })
        .collect()
}

async fn run_chain(events: Vec<Event>, mut analyzers: Vec<Box<dyn Analyzer>>) -> Vec<Event> {
    let stream = futures::stream::iter(events);
    let processed = AnalyzerProcessor::process_through_analyzers(Box::pin(stream), &mut analyzers)
        .await
        .expect("chain must not fail");
    processed.collect().await
}

fn http_events(out: &[Event]) -> Vec<&Event> {
    out.iter()
        .filter(|event| event.source == "http_parser")
        .collect()
}

fn codes(out: &[Event]) -> Vec<String> {
    out.iter()
        .filter(|event| event.source == "http2")
        .filter_map(|event| {
            event
                .data
                .get("code")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect()
}

#[tokio::test]
async fn single_stream_fixture_projects_request_and_response() {
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("POST")
            .uri("https://api.test/json")
            .header("content-type", "application/json")
            .body(())
            .unwrap();
        let (response, mut body) = send_request.send_request(request, false).unwrap();
        body.send_data(bytes::Bytes::from_static(b"ping"), true)
            .unwrap();
        let response = response.await.expect("response arrives");
        assert_eq!(response.status().as_u16(), 200);
        let mut recv = response.into_body();
        while let Some(chunk) = recv.data().await {
            let chunk = chunk.unwrap();
            let _ = recv.flow_control().release_capacity(chunk.len());
        }
    })
    .await;

    let out = run_chain(recorded_events(chunks), vec![Box::new(Http2Parser::new())]).await;
    let http = http_events(&out);
    let request = http
        .iter()
        .find(|event| event.data["message_type"] == "request")
        .expect("request fact");
    assert_eq!(request.data["method"], "POST");
    assert_eq!(request.data["path"], "/json");
    assert_eq!(request.data["protocol"], "HTTP/2");
    assert_eq!(request.data["transport"], "h2");
    assert_eq!(request.data["h2_stream_id"], 1);
    assert_eq!(request.data["headers"]["content-type"], "application/json");
    assert_eq!(request.data["captured_tls"]["ssl_ptr"], 9001);

    let response = http
        .iter()
        .find(|event| event.data["message_type"] == "response")
        .expect("response fact");
    assert_eq!(response.data["status_code"], 200);
    assert_eq!(response.data["h2_stream_id"], 1);
    assert_eq!(response.data["content_type"], "application/json");
    assert_eq!(response.data["body"], "{\"echo\":ping}");

    // Raw capture is preserved byte-exactly and marked h2.
    let raw: Vec<&Event> = out.iter().filter(|event| event.source == "ssl").collect();
    assert!(!raw.is_empty());
    for event in &raw {
        assert_eq!(event.data["transport"], "h2");
        assert!(event.data.get("data_b64").is_some());
        assert!(event.data.get("data").is_none());
    }
    assert!(
        codes(&out).is_empty(),
        "clean session diagnostics: {out:#?}"
    );
}

#[tokio::test]
async fn multiplexed_streams_pair_by_stream_id_without_crossing() {
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let mut tasks = Vec::new();
        for index in 0..3 {
            let request = http::Request::builder()
                .method("GET")
                .uri(format!("https://api.test/json?stream={index}"))
                .body(())
                .unwrap();
            let (response, _body) = send_request.send_request(request, true).unwrap();
            tasks.push(tokio::spawn(async move {
                let response = response.await.unwrap();
                let mut recv = response.into_body();
                while let Some(chunk) = recv.data().await {
                    let chunk = chunk.unwrap();
                    let _ = recv.flow_control().release_capacity(chunk.len());
                }
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
    })
    .await;

    let out = run_chain(recorded_events(chunks), vec![Box::new(Http2Parser::new())]).await;
    let http = http_events(&out);
    let mut request_ids: Vec<u64> = http
        .iter()
        .filter(|event| event.data["message_type"] == "request")
        .map(|event| event.data["h2_stream_id"].as_u64().unwrap())
        .collect();
    let mut response_ids: Vec<u64> = http
        .iter()
        .filter(|event| event.data["message_type"] == "response")
        .map(|event| event.data["h2_stream_id"].as_u64().unwrap())
        .collect();
    request_ids.sort_unstable();
    response_ids.sort_unstable();
    assert_eq!(request_ids, response_ids, "pairing must be by stream id");
    assert_eq!(request_ids, vec![1, 3, 5]);
}

#[tokio::test]
async fn continuation_and_hpack_dynamic_table_reuse_decode_every_header() {
    let large = "z".repeat(20_000);
    let chunks = record_session(move |send_request| async move {
        let mut send_request = send_request;
        for _ in 0..2 {
            let request = http::Request::builder()
                .method("GET")
                .uri("https://api.test/big-headers")
                .header("x-large-request", &large)
                .body(())
                .unwrap();
            let (response, _body) = send_request.send_request(request, true).unwrap();
            let response = response.await.unwrap();
            let mut recv = response.into_body();
            while let Some(chunk) = recv.data().await {
                let chunk = chunk.unwrap();
                let _ = recv.flow_control().release_capacity(chunk.len());
            }
        }
    })
    .await;

    let out = run_chain(recorded_events(chunks), vec![Box::new(Http2Parser::new())]).await;
    let requests: Vec<&Event> = http_events(&out)
        .into_iter()
        .filter(|event| event.data["message_type"] == "request")
        .collect();
    let responses: Vec<&Event> = http_events(&out)
        .into_iter()
        .filter(|event| event.data["message_type"] == "response")
        .collect();
    assert_eq!(requests.len(), 2, "both requests decoded: {out:#?}");
    assert_eq!(responses.len(), 2);
    for request in &requests {
        assert_eq!(
            request.data["headers"]["x-large-request"]
                .as_str()
                .map(str::len),
            Some(20_000),
            "CONTINUATION + HPACK reuse must decode the full header"
        );
    }
    for response in &responses {
        assert_eq!(
            response.data["headers"]["x-large-response"]
                .as_str()
                .map(str::len),
            Some(20_000)
        );
    }
}

#[tokio::test]
async fn sse_over_h2_reaches_the_existing_sse_processor() {
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("POST")
            .uri("https://api.test/sse")
            .body(())
            .unwrap();
        let (response, _body) = send_request.send_request(request, true).unwrap();
        let response = response.await.unwrap();
        let mut recv = response.into_body();
        while let Some(chunk) = recv.data().await {
            let chunk = chunk.unwrap();
            let _ = recv.flow_control().release_capacity(chunk.len());
        }
    })
    .await;

    let out = run_chain(
        recorded_events(chunks),
        vec![
            Box::new(Http2Parser::new()),
            Box::new(SSEProcessor::new_with_timeout(30_000)),
            Box::new(HTTPParser::new()),
        ],
    )
    .await;
    let sse: Vec<&Event> = out
        .iter()
        .filter(|event| event.source == "sse_processor")
        .collect();
    assert!(
        !sse.is_empty(),
        "SSE over H2 must reach SSEProcessor; sources: {:?}",
        out.iter()
            .map(|event| event.source.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        sse.iter().any(|event| {
            event
                .data
                .get("sse_events")
                .and_then(Value::as_array)
                .is_some_and(|events| !events.is_empty())
        }),
        "SSE accumulator produced no frames: {sse:#?}"
    );
}

#[tokio::test]
async fn grpc_streaming_reads_length_prefixes_and_trailers() {
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("POST")
            .uri("https://api.test/grpc")
            .header("content-type", "application/grpc+proto")
            .body(())
            .unwrap();
        let (response, mut body) = send_request.send_request(request, false).unwrap();
        let mut message = vec![0u8];
        message.extend_from_slice(&3u32.to_be_bytes());
        message.extend_from_slice(b"abc");
        body.send_data(bytes::Bytes::from(message), true).unwrap();
        let response = response.await.unwrap();
        let mut recv = response.into_body();
        while let Some(chunk) = recv.data().await {
            let chunk = chunk.unwrap();
            let _ = recv.flow_control().release_capacity(chunk.len());
        }
        let trailers = recv.trailers().await.unwrap().unwrap();
        assert_eq!(trailers.get("grpc-status").unwrap(), "0");
    })
    .await;

    let out = run_chain(recorded_events(chunks), vec![Box::new(Http2Parser::new())]).await;
    let request = http_events(&out)
        .into_iter()
        .find(|event| event.data["message_type"] == "request")
        .expect("grpc request fact");
    assert_eq!(request.data["grpc"], true);
    assert_eq!(request.data["grpc_message_count"], 1);
    assert_eq!(request.data["grpc_message_lengths"], json!([3]));

    let response = http_events(&out)
        .into_iter()
        .find(|event| event.data["message_type"] == "response")
        .expect("grpc response fact");
    assert_eq!(response.data["grpc_status"], 0);
    assert_eq!(response.data["grpc_message"], "ok");
    // Three messages were sent: hello(5), "wor"(4) prefix then "ld" tail (4).
    assert_eq!(response.data["grpc_message_count"], 2);
    assert_eq!(response.data["grpc_message_lengths"], json!([5, 4]));
    assert_eq!(response.data["h2_trailers"]["grpc-status"], "0");
    assert!(response.data.get("body").is_none_or(Value::is_null));
}

#[tokio::test]
async fn rst_stream_is_surfaced_as_a_diagnostic() {
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("GET")
            .uri("https://api.test/reset")
            .body(())
            .unwrap();
        let (response, mut body) = send_request.send_request(request, true).unwrap();
        body.send_reset(h2::Reason::CANCEL);
        let _ = response.await;
        // Let the spawned connection driver actually write the RST_STREAM frame
        // into the recorded plaintext before the session is torn down.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    })
    .await;

    let out = run_chain(recorded_events(chunks), vec![Box::new(Http2Parser::new())]).await;
    let diagnostics = codes(&out);
    assert!(
        diagnostics.iter().any(|code| code == "rst_stream"),
        "RST_STREAM must be diagnosed, got {diagnostics:?}"
    );
    assert!(
        diagnostics.contains(&"stream_unterminated".to_string())
            || out
                .iter()
                .any(|event| event.data["message_type"] == "request"),
        "the request must still be surfaced"
    );
}

#[tokio::test]
async fn split_frames_and_half_packets_are_reassembled() {
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("POST")
            .uri("https://api.test/json")
            .body(())
            .unwrap();
        let (response, mut body) = send_request.send_request(request, false).unwrap();
        body.send_data(bytes::Bytes::from_static(b"x"), true)
            .unwrap();
        let response = response.await.unwrap();
        let mut recv = response.into_body();
        while let Some(chunk) = recv.data().await {
            let chunk = chunk.unwrap();
            let _ = recv.flow_control().release_capacity(chunk.len());
        }
    })
    .await;

    // Re-split every recorded write into single bytes, as a worst-case SSL_read
    // boundary pattern.
    let mut split = Vec::new();
    for (direction, bytes) in chunks {
        for piece in bytes.chunks(1) {
            split.push((direction, piece.to_vec()));
        }
    }
    let out = run_chain(recorded_events(split), vec![Box::new(Http2Parser::new())]).await;
    let http = http_events(&out);
    assert!(
        http.iter()
            .any(|event| event.data["message_type"] == "response"
                && event.data["status_code"] == 200),
        "single-byte chunks must still reassemble: {out:#?}"
    );
}

#[test]
fn hostile_and_malformed_frames_never_panic() {
    let mut preface = Vec::from(&b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"[..]);
    preface.extend_from_slice(&[0, 0, 0, 4, 0, 0, 0, 0, 0]);
    // HEADERS on stream 0 is a connection error.
    preface.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0, 0]);
    let events = vec![
        ssl_event("WRITE/SEND", &preface, 1),
        ssl_event("WRITE/SEND", &[0xff; 64], 2),
        ssl_event("READ/RECV", &[0x00, 0x00, 0x01, 0x04, 0x00], 3),
    ];
    let out = futures::executor::block_on(run_chain(events, vec![Box::new(Http2Parser::new())]));
    assert!(out.iter().any(|event| event.source == "ssl"));
    assert!(
        !codes(&out).is_empty(),
        "malformed frames must be diagnosed"
    );
    assert!(hostile_no_panic_marker(&out));
}

fn hostile_no_panic_marker(out: &[Event]) -> bool {
    // Reaching this point at all proves no panic; the summary proves the
    // connection was still accounted for.
    out.iter()
        .any(|event| event.data["event"] == "HTTP2_CONNECTION_SUMMARY")
}

#[tokio::test]
async fn h1_capture_regression_is_unchanged() {
    let request =
        b"POST /v1/messages HTTP/1.1\r\nHost: api.anthropic.com\r\nContent-Length: 2\r\n\r\n{}";
    let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ok\":true}";
    let events = vec![
        ssl_event("WRITE/SEND", request, 1),
        ssl_event("READ/RECV", response, 2),
    ];
    let out = run_chain(
        events,
        vec![Box::new(Http2Parser::new()), Box::new(HTTPParser::new())],
    )
    .await;
    assert!(
        out.iter()
            .filter(|event| event.source == "ssl")
            .all(|event| event.data.get("transport").is_none()),
        "HTTP/1.x must not be claimed as h2: {out:#?}"
    );
    let http = http_events(&out);
    assert!(http.iter().any(|event| {
        event.data["message_type"] == "request" && event.data["method"] == "POST"
    }));
    assert!(
        http.iter().any(|event| {
            event.data["message_type"] == "response" && event.data["status_code"] == 200
        }),
        "HTTP/1.x regression: {out:#?}"
    );
}

#[tokio::test]
async fn h2_json_response_reaches_the_call_observation_path() {
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("POST")
            .uri("https://api.anthropic.test/v1/messages")
            .header("content-type", "application/json")
            .body(())
            .unwrap();
        let (response, _body) = send_request.send_request(request, true).unwrap();
        let response = response.await.unwrap();
        let mut recv = response.into_body();
        while let Some(chunk) = recv.data().await {
            let chunk = chunk.unwrap();
            let _ = recv.flow_control().release_capacity(chunk.len());
        }
    })
    .await;

    let raw = chunks.clone();
    let out = run_chain(
        recorded_events(chunks),
        vec![
            Box::new(Http2Parser::new()),
            Box::new(mtagentlens::framework::analyzers::CallObservationAnalyzer::new()),
        ],
    )
    .await;

    let response = http_events(&out)
        .into_iter()
        .find(|event| event.data["message_type"] == "response")
        .expect("response event");
    let observations = response.data["call_observations"]
        .as_array()
        .unwrap_or_else(|| panic!("no call observations: {response:#?}"));
    assert_eq!(observations.len(), 1, "{response:#?}");
    assert_eq!(observations[0]["protocol"], "anthropic");
    assert_eq!(observations[0]["model"], "claude-test");
    assert_eq!(observations[0]["input_tokens"], 3);

    // The raw projection is byte-exact: the data_b64 payload of every raw event,
    // concatenated, equals the recorded plaintext.
    let mut expected = Vec::new();
    for (_, bytes) in raw {
        expected.extend_from_slice(&bytes);
    }
    let mut actual = Vec::new();
    for event in out.iter().filter(|event| event.source == "ssl") {
        let encoded = event.data["data_b64"].as_str().expect("data_b64");
        actual.extend_from_slice(
            &base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap(),
        );
    }
    assert_eq!(actual, expected, "captured bytes must be byte-exact");
}

#[tokio::test]
async fn long_connection_pairs_more_than_one_hundred_sequential_requests() {
    const REQUESTS: usize = 130;
    let chunks = record_session(move |send_request| async move {
        let mut send_request = send_request;
        for _ in 0..REQUESTS {
            let request = http::Request::builder()
                .method("GET")
                .uri("https://api.test/json")
                .body(())
                .unwrap();
            let (response, _body) = send_request.send_request(request, true).unwrap();
            let response = response.await.expect("response");
            let mut recv = response.into_body();
            while let Some(chunk) = recv.data().await {
                let chunk = chunk.unwrap();
                let _ = recv.flow_control().release_capacity(chunk.len());
            }
        }
    })
    .await;

    let out = run_chain(recorded_events(chunks), vec![Box::new(Http2Parser::new())]).await;
    let http = http_events(&out);
    let mut request_ids: Vec<u64> = http
        .iter()
        .filter(|event| event.data["message_type"] == "request")
        .map(|event| event.data["h2_stream_id"].as_u64().unwrap())
        .collect();
    let mut response_ids: Vec<u64> = http
        .iter()
        .filter(|event| event.data["message_type"] == "response")
        .map(|event| event.data["h2_stream_id"].as_u64().unwrap())
        .collect();
    request_ids.sort_unstable();
    response_ids.sort_unstable();
    let expected: Vec<u64> = (0..REQUESTS).map(|index| (index * 2 + 1) as u64).collect();
    assert_eq!(request_ids, expected, "every request must be projected");
    assert_eq!(
        response_ids, expected,
        "responses past the old 100-stream cap must still pair"
    );
    let diagnostics = codes(&out);
    assert!(
        !diagnostics.iter().any(|code| code == "connection_error"
            || code == "stream_preopen_limit"
            || code == "stream_preopen_cumulative_limit"),
        "long connection must not degrade: {diagnostics:?}"
    );
}

#[tokio::test]
async fn peer_resets_do_not_exhaust_a_long_connection() {
    const TOTAL: usize = 45;
    const TAIL: usize = 10;
    let chunks = record_session(move |send_request| async move {
        let mut send_request = send_request;
        for index in 0..TOTAL {
            let request = http::Request::builder()
                .method("GET")
                .uri("https://api.test/json")
                .body(())
                .unwrap();
            let (response, mut body) = send_request.send_request(request, true).unwrap();
            if index % 3 == 0 {
                body.send_reset(h2::Reason::CANCEL);
                let _ = response.await;
            } else {
                let response = response.await.expect("response");
                let mut recv = response.into_body();
                while let Some(chunk) = recv.data().await {
                    let chunk = chunk.unwrap();
                    let _ = recv.flow_control().release_capacity(chunk.len());
                }
            }
        }
        // Requests after the resets must still be answerable.
        for _ in 0..TAIL {
            let request = http::Request::builder()
                .method("GET")
                .uri("https://api.test/json")
                .body(())
                .unwrap();
            let (response, _body) = send_request.send_request(request, true).unwrap();
            let response = response.await.expect("tail response");
            let mut recv = response.into_body();
            while let Some(chunk) = recv.data().await {
                let chunk = chunk.unwrap();
                let _ = recv.flow_control().release_capacity(chunk.len());
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    })
    .await;

    let out = run_chain(recorded_events(chunks), vec![Box::new(Http2Parser::new())]).await;
    let last_id = ((TOTAL + TAIL) * 2 - 1) as u64;
    let http = http_events(&out);
    assert!(
        http.iter()
            .any(|event| event.data["message_type"] == "response"
                && event.data["h2_stream_id"] == last_id),
        "a response after many peer resets must still pair to stream {last_id}"
    );
    let diagnostics = codes(&out);
    assert!(
        diagnostics.iter().any(|code| code == "rst_stream"),
        "peer resets must be diagnosed: {diagnostics:?}"
    );
    assert!(
        !diagnostics.iter().any(|code| code == "connection_error"),
        "peer resets must not kill the response shadow: {diagnostics:?}"
    );
}

#[tokio::test]
async fn coalesced_first_server_read_still_pairs_responses() {
    // Real G1 capture: one SSL_read returned SETTINGS plus response HEADERS.
    // Merging the whole server direction into one event reproduces that.
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("GET")
            .uri("https://api.test/json")
            .body(())
            .unwrap();
        let (response, _body) = send_request.send_request(request, true).unwrap();
        let response = response.await.expect("response");
        let mut recv = response.into_body();
        while let Some(chunk) = recv.data().await {
            let chunk = chunk.unwrap();
            let _ = recv.flow_control().release_capacity(chunk.len());
        }
    })
    .await;

    let mut client_to_server = Vec::new();
    let mut server_to_client = Vec::new();
    for (direction, bytes) in chunks {
        match direction {
            Direction::ClientToServer => client_to_server.push(bytes),
            Direction::ServerToClient => server_to_client.extend_from_slice(&bytes),
        }
    }
    let mut events: Vec<Event> = client_to_server
        .into_iter()
        .enumerate()
        .map(|(index, bytes)| ssl_event("WRITE/SEND", &bytes, index as u64 + 1))
        .collect();
    events.push(ssl_event("READ/RECV", &server_to_client, 999));

    let out = run_chain(events, vec![Box::new(Http2Parser::new())]).await;
    let diagnostics = codes(&out);
    assert!(
        !diagnostics.iter().any(|code| code == "connection_error"),
        "coalesced SETTINGS+response read must not kill the shadow: {diagnostics:?}"
    );
    assert!(
        http_events(&out)
            .iter()
            .any(|event| event.data["message_type"] == "response"
                && event.data["status_code"] == 200),
        "response fact missing after coalesced first read: {out:#?}"
    );
}

#[tokio::test]
async fn delayed_peer_reset_after_request_end_is_observed() {
    // Real G1 capture: the client cancelled a stream after its request body had
    // already ended. The shadow server must still observe that RST_STREAM.
    let chunks = record_session(|send_request| async move {
        let mut send_request = send_request;
        let request = http::Request::builder()
            .method("GET")
            .uri("https://api.test/slow")
            .body(())
            .unwrap();
        let (response, mut body) = send_request.send_request(request, true).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        body.send_reset(h2::Reason::CANCEL);
        let _ = response.await;
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    })
    .await;
    let out = run_chain(recorded_events(chunks), vec![Box::new(Http2Parser::new())]).await;
    let diagnostics = codes(&out);
    assert!(
        diagnostics.iter().any(|code| code == "rst_stream"),
        "delayed peer RST_STREAM must be observed: {diagnostics:?}"
    );
    assert!(
        !diagnostics.iter().any(|code| code == "stream_unterminated"),
        "observed reset stream must not be reported as unterminated: {diagnostics:?}"
    );
    let summary = out
        .iter()
        .find(|event| event.data["event"] == "HTTP2_CONNECTION_SUMMARY")
        .expect("connection summary");
    assert_eq!(summary.data["stream_resets"], 1);
    assert_eq!(summary.data["connection_errors"], 0);
}
