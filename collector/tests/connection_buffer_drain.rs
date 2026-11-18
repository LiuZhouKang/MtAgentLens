// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Behavioral gate for `ConnectionBuffer` end-of-stream draining.
//!
//! The old implementation kept a one-event `pending` queue: every later event
//! was queued instead of processed, and the last queued event was never
//! emitted. These tests drive a finite stream with no follow-up event and
//! assert that the assembled request, the final response, and all non-SSL
//! events survive.

use futures::StreamExt;
use mtagentlens::framework::analyzers::{Analyzer, ConnectionBuffer};
use mtagentlens::framework::core::Event;
use serde_json::{Value, json};

const REQ_METADATA_START_NS: u64 = 9_999;

fn ssl_event(timestamp: u64, pid: u32, function: &str, data: &str) -> Event {
    Event::new_with_timestamp(
        timestamp,
        "ssl".to_string(),
        pid,
        "node".to_string(),
        json!({
            "function": function,
            "pid": pid,
            "tid": 7,
            "ssl_ptr": 0xAAAA,
            "start_time_ns": REQ_METADATA_START_NS,
            "latency_ms": 0.5,
            "data": data,
            // Rewriting `data` invalidates the transport copy; the synthesized
            // request must not expose this stale field.
            "data_b64": "c3RhbGU=",
            "data_b64_source": "capture",
        }),
    )
}

fn request_start(timestamp: u64, pid: u32, path: &str, body: &str) -> Event {
    ssl_event(
        timestamp,
        pid,
        "WRITE/SEND",
        &format!("POST {path} HTTP/1.1\r\nHost: x\r\n\r\n{body}"),
    )
}

fn request_continuation(timestamp: u64, pid: u32, body: &str) -> Event {
    ssl_event(timestamp, pid, "WRITE/SEND", body)
}

fn response(timestamp: u64, pid: u32, body: &str) -> Event {
    ssl_event(
        timestamp,
        pid,
        "READ/RECV",
        &format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
}

fn response_fragment(timestamp: u64, pid: u32, data: &str) -> Event {
    ssl_event(timestamp, pid, "READ/RECV", data)
}

fn data_of(event: &Event) -> &str {
    event.data.get("data").and_then(Value::as_str).unwrap_or("")
}

fn non_ssl_event(timestamp: u64, source: &str, marker: &str) -> Event {
    Event::new_with_timestamp(
        timestamp,
        source.to_string(),
        42,
        "node".to_string(),
        json!({ "marker": marker }),
    )
}

async fn run(cb: &mut ConnectionBuffer, events: Vec<Event>) -> Vec<Event> {
    cb.process(Box::pin(futures::stream::iter(events)))
        .await
        .unwrap()
        .collect()
        .await
}

#[tokio::test]
async fn final_read_emits_assembled_request_then_response_without_followup() {
    let mut cb = ConnectionBuffer::new();
    let final_response = response(20, 42, "ok");
    let out = run(
        &mut cb,
        vec![
            request_start(10, 42, "/mcp", "{\"jsonrpc\":"),
            request_continuation(11, 42, "\"2.0\"}"),
            final_response.clone(),
        ],
    )
    .await;

    assert_eq!(out.len(), 2, "request and final read must both be emitted");
    assert_eq!(
        data_of(&out[0]),
        "POST /mcp HTTP/1.1\r\nHost: x\r\n\r\n{\"jsonrpc\":\"2.0\"}",
        "the request body must be assembled"
    );
    assert_eq!(
        out[0].data.get("function").and_then(Value::as_str),
        Some("WRITE/SEND"),
        "synthesized request must keep the request direction"
    );
    assert_eq!(out[0].timestamp, 10, "request start timestamp is preserved");
    assert_eq!(out[0].pid, 42);
    assert_eq!(out[0].source, "ssl");
    assert_eq!(
        out[0].data.get("start_time_ns").and_then(Value::as_u64),
        Some(REQ_METADATA_START_NS),
        "captured start_time metadata is preserved"
    );
    assert!(
        out[0].data.get("data_b64").is_none(),
        "stale transport bytes must be removed"
    );
    assert_eq!(
        out[1], final_response,
        "final read passes through unchanged"
    );
}

#[tokio::test]
async fn sequential_header_body_writes_and_normalized_reads_keep_reassembling() {
    let mut cb = ConnectionBuffer::new();
    let first_response = response(13, 42, "one");
    let second_response = response(23, 42, "two");
    let out = run(
        &mut cb,
        vec![
            request_start(10, 42, "/first", "{\"n\":"),
            request_continuation(11, 42, "1}"),
            first_response.clone(),
            request_start(20, 42, "/second", "{\"n\":"),
            request_continuation(21, 42, "2}"),
            second_response.clone(),
        ],
    )
    .await;

    assert_eq!(out.len(), 4, "both request/response pairs must be emitted");
    assert_eq!(
        data_of(&out[0]),
        "POST /first HTTP/1.1\r\nHost: x\r\n\r\n{\"n\":1}"
    );
    assert_eq!(out[1], first_response);
    assert_eq!(
        data_of(&out[2]),
        "POST /second HTTP/1.1\r\nHost: x\r\n\r\n{\"n\":2}"
    );
    assert_eq!(out[3], second_response);
    assert_eq!(out[0].timestamp, 10);
    assert_eq!(out[2].timestamp, 20);
}

#[tokio::test]
async fn non_ssl_and_payloadless_ssl_events_pass_through_without_loss() {
    let mut cb = ConnectionBuffer::new();
    let process_event = non_ssl_event(10, "process", "process-before");
    let handshake = Event::new_with_timestamp(
        12,
        "ssl".to_string(),
        42,
        "node".to_string(),
        json!({
            "function": "HANDSHAKE",
            "pid": 42,
            "tid": 7,
            "ssl_ptr": 0xAAAA,
        }),
    );
    let stdio_event = non_ssl_event(14, "stdio", "stdio-between");
    let final_response = response(15, 42, "ok");
    let out = run(
        &mut cb,
        vec![
            process_event.clone(),
            request_start(11, 42, "/raw", "{}"),
            handshake.clone(),
            stdio_event.clone(),
            final_response.clone(),
        ],
    )
    .await;

    assert_eq!(
        out.len(),
        5,
        "non-SSL and payload-less SSL events must not be dropped"
    );
    assert_eq!(out[0], process_event);
    assert_eq!(out[1], handshake);
    assert_eq!(out[2], stdio_event);
    assert_eq!(data_of(&out[3]), "POST /raw HTTP/1.1\r\nHost: x\r\n\r\n{}");
    assert_eq!(out[4], final_response);
}

#[tokio::test]
async fn same_ssl_ptr_across_pids_is_not_mixed() {
    let mut cb = ConnectionBuffer::new();
    let response_a = response(13, 42, "a");
    let response_b = response(14, 43, "b");
    let out = run(
        &mut cb,
        vec![
            request_start(10, 42, "/a", "A"),
            request_start(11, 43, "/b", "B"),
            response_a.clone(),
            response_b.clone(),
        ],
    )
    .await;

    assert_eq!(out.len(), 4);
    assert_eq!(data_of(&out[0]), "POST /a HTTP/1.1\r\nHost: x\r\n\r\nA");
    assert_eq!(out[0].pid, 42);
    assert_eq!(out[1], response_a);
    assert_eq!(data_of(&out[2]), "POST /b HTTP/1.1\r\nHost: x\r\n\r\nB");
    assert_eq!(out[2].pid, 43);
    assert_eq!(out[3], response_b);
    assert!(
        !data_of(&out[0]).contains("/b") && !data_of(&out[2]).contains("/a"),
        "connections sharing an SSL* address across processes must stay separate"
    );
}

#[tokio::test]
async fn end_of_input_releases_unfinished_request_as_partial_diagnostic() {
    let mut cb = ConnectionBuffer::new();
    let out = run(
        &mut cb,
        vec![
            request_start(10, 42, "/unfinished", "{\"partial\":"),
            request_continuation(11, 42, "true}"),
        ],
    )
    .await;

    assert_eq!(
        out.len(),
        1,
        "an unfinished request must be released at end of input"
    );
    assert_eq!(
        data_of(&out[0]),
        "POST /unfinished HTTP/1.1\r\nHost: x\r\n\r\n{\"partial\":true}"
    );
    assert_eq!(
        out[0].data.get("partial").and_then(Value::as_bool),
        Some(true),
        "unfinished request must be marked partial so parsers skip it"
    );
    assert_eq!(
        out[0].data.get("decode_status").and_then(Value::as_str),
        Some("incomplete")
    );
    assert_eq!(out[0].timestamp, 10);
}

#[tokio::test]
async fn partial_response_fragment_is_unchanged_and_full_response_triggers_emission() {
    let mut cb = ConnectionBuffer::new();
    let partial_fragment = response_fragment(11, 42, "HTTP/1.1 200 OK\r\n\r\npartial-body");
    let partial_fragment = {
        let mut event = partial_fragment;
        event.data["partial"] = json!(true);
        event
    };
    let final_response = response(13, 42, "ok");
    let out = run(
        &mut cb,
        vec![
            request_start(10, 42, "/partial", "{}"),
            partial_fragment.clone(),
            final_response.clone(),
        ],
    )
    .await;

    assert_eq!(out.len(), 3);
    assert_eq!(
        out[0], partial_fragment,
        "partial response fragments must pass through already unchanged"
    );
    assert_eq!(
        data_of(&out[1]),
        "POST /partial HTTP/1.1\r\nHost: x\r\n\r\n{}"
    );
    assert_eq!(out[2], final_response);
}
