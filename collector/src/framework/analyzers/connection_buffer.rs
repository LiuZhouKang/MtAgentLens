// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// connection_buffer.rs — Per-connection SSL_write reassembly.
//
// Problem: SSL_write data is captured in per-call eBPF uprobe events.
// Large request bodies (e.g., Anthropic API POST with system prompts +
// CLAUDE.md) span multiple SSL_write calls, producing fragments.
//
// Solution: Accumulate SSL_write data per TLS connection. When the final
// response event arrives for that connection, emit the assembled body as a
// synthetic SSL_write event immediately, followed by the original response.
// Every event is handled exactly once; there is no queue that depends on a
// later event to drain.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::framework::Event;
use crate::framework::analyzers::Analyzer;
use crate::framework::analyzers::AnalyzerError;
use crate::framework::runners::EventStream;
use futures::StreamExt;
use serde_json::Value;
use serde_json::json;

/// Identifies one TLS connection for reassembly purposes.
///
/// `tid` alone is NOT sufficient: Node runs a single-threaded event loop, so
/// one tid multiplexes many concurrent sockets. Accumulating by tid therefore
/// concatenates *different* requests' bodies (verified: 6 concurrent OpenClaw
/// calls produced 17 synthesized requests of which only 4 parsed as JSON).
///
/// `ssl_ptr` is the `SSL*` object captured by the tls_capture uprobe — stable
/// for the life of a connection and distinct across concurrent connections.
/// It is only unique within one process, so the captured pid is part of the
/// key; the same virtual address in two processes must not share a buffer.
/// Older captures lack the field, so we fall back to pid+tid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum ConnKey {
    SslPtr { pid: u32, ssl_ptr: u64 },
    PidTid { pid: u32, tid: u64 },
}

fn captured_pid(event: &Event) -> u32 {
    event
        .data
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .unwrap_or(event.pid)
}

fn conn_key(event: &Event, tid: u64) -> ConnKey {
    let pid = captured_pid(event);
    match event.data.get("ssl_ptr").and_then(Value::as_u64) {
        Some(ptr) if ptr != 0 => ConnKey::SslPtr { pid, ssl_ptr: ptr },
        _ => ConnKey::PidTid { pid, tid },
    }
}

/// Per-connection reassembly state.
///
/// `origin` is the event that opened the request. It carries the timestamp,
/// pid, comm, source and captured metadata (e.g. `start_time_ns`, `ssl_ptr`)
/// that the synthetic request must preserve. `origin` is `None` whenever no
/// request body is being assembled, which is also what makes response-body
/// fragments pass through untouched.
#[derive(Debug, Default)]
struct ConnBuf {
    data: Vec<u8>,
    origin: Option<Event>,
}

/// A single SSL_write larger than this, or an assembled request that would
/// exceed it, is passed through / released as partial instead of being held.
/// This bounds per-connection memory (matches the historical 64KB threshold).
const MAX_ASSEMBLY_BYTES: usize = 64 * 1024;
/// At most 4 MiB of request payloads can be pending across this analyzer.
const MAX_CONNECTIONS: usize = 64;

/// True when the payload begins an HTTP request line, e.g. `POST /x HTTP/1.1`.
fn is_request_start(raw: &str) -> bool {
    const METHODS: [&str; 7] = [
        "GET ", "POST ", "PUT ", "DELETE ", "HEAD ", "OPTIONS ", "PATCH ",
    ];
    METHODS.iter().any(|m| raw.starts_with(m)) && raw.contains(" HTTP/1.")
}

/// True when the payload begins an HTTP response status line.
fn is_response_start(raw: &str) -> bool {
    raw.starts_with("HTTP/")
}

/// Keep the request-start provenance without retaining a second copy of the
/// first fragment's payload (which is already being accumulated as bytes).
fn request_origin(event: &Event) -> Event {
    let mut origin = event.clone();
    if let Some(object) = origin.data.as_object_mut() {
        object.remove("data");
        object.remove("data_b64");
        object.remove("data_b64_source");
    }
    origin
}

/// Build the synthetic request event from the original request-start event.
///
/// `function` is intentionally inherited from the origin: the synthesized
/// event is a request (`WRITE/SEND`), never a copy of the response's
/// `READ/RECV` provenance. `data_b64` is removed because it still describes
/// the first fragment, not the assembled body.
fn synthesize_request(origin: &Event, body: &[u8], incomplete: Option<&str>) -> Event {
    let mut data = origin.data.clone();
    data["data"] = Value::String(String::from_utf8_lossy(body).into_owned());
    data["buf_size"] = Value::from(body.len());
    data["len"] = Value::from(body.len());
    if let Some(object) = data.as_object_mut() {
        object.remove("data_b64");
        object.remove("data_b64_source");
        if let Some(reason) = incomplete {
            object.insert("partial".to_string(), Value::Bool(true));
            object.insert("decode_status".to_string(), json!("incomplete"));
            object.insert(
                "decode_error".to_string(),
                Value::String(reason.to_string()),
            );
            object.insert("normalized_from".to_string(), json!("connection_buffer"));
        }
    }
    Event::new_with_timestamp(
        origin.timestamp,
        origin.source.clone(),
        origin.pid,
        origin.comm.clone(),
        data,
    )
}

type SessionBuffers = Arc<Mutex<HashMap<ConnKey, ConnBuf>>>;

pub struct ConnectionBuffer {
    buffers: SessionBuffers,
}

impl Default for ConnectionBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnectionBuffer {
    pub fn new() -> Self {
        Self {
            buffers: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

/// Process exactly one input event into zero or more output events.
///
/// Output order is the input order plus the synthetic request emitted
/// immediately before the response that completes it.
fn process_event(buffers: &SessionBuffers, event: Event) -> Vec<Event> {
    // Only process raw SSL events; everything else is untouched and immediate.
    if event.source != "ssl" {
        return vec![event];
    }

    // Response fragments held by PayloadNormalizer are not requests; treating
    // them as continued request bodies corrupts the state. Pass them through
    // exactly as captured and let the final decoded response drain the request.
    if event.data.get("partial").and_then(Value::as_bool) == Some(true) {
        return vec![event];
    }

    let data = &event.data;
    let tid = match data.get("tid").and_then(Value::as_u64) {
        Some(t) => t,
        None => return vec![event],
    };

    let raw_data = match data.get("data").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s,
        _ => return vec![event],
    };

    // Direction is inferred from content: the tls_capture uprobe does not
    // populate a direction field. Key by connection, not by tid.
    let key = conn_key(&event, tid);

    if is_response_start(raw_data) {
        // A response starts here. Emit whatever request accumulated first,
        // then pass the original response through immediately. Removing the
        // entry also makes later response-body fragments pass through.
        let (body, origin) = {
            let mut bufs = buffers.lock().unwrap();
            match bufs.remove(&key) {
                Some(entry) => (entry.data, entry.origin),
                None => (Vec::new(), None),
            }
        };

        let mut out = Vec::with_capacity(2);
        if let Some(origin) = origin
            && !body.is_empty()
        {
            out.push(synthesize_request(&origin, &body, None));
        }
        out.push(event);
        out
    } else if is_request_start(raw_data) {
        // A new request begins. Release a previous unfinished request as a
        // partial diagnostic instead of silently discarding it.
        let mut out = Vec::new();
        let mut bufs = buffers.lock().unwrap();
        if let Some(mut previous) = bufs.remove(&key)
            && !previous.data.is_empty()
            && let Some(origin) = previous.origin.take()
        {
            out.push(synthesize_request(
                &origin,
                &previous.data,
                Some("a new request started before the previous response completed"),
            ));
        }

        if raw_data.len() < MAX_ASSEMBLY_BYTES {
            if bufs.len() >= MAX_CONNECTIONS {
                let oldest = bufs
                    .iter()
                    .min_by_key(|(key, entry)| {
                        (
                            entry.origin.as_ref().map_or(0, |event| event.timestamp),
                            **key,
                        )
                    })
                    .map(|(key, _)| *key);
                if let Some(entry) = oldest.and_then(|key| bufs.remove(&key))
                    && let Some(origin) = entry.origin
                {
                    out.push(synthesize_request(
                        &origin,
                        &entry.data,
                        Some("request stream capacity exceeded"),
                    ));
                }
            }
            let mut entry = ConnBuf {
                data: Vec::with_capacity(raw_data.len()),
                origin: Some(request_origin(&event)),
            };
            entry.data.extend_from_slice(raw_data.as_bytes());
            bufs.insert(key, entry);
            out
        } else {
            // Very large single write — pass through directly.
            out.push(event);
            out
        }
    } else {
        // Continuation fragment. Only accumulate while a request is active;
        // payload that starts mid-response has no request provenance and is
        // passed through untouched.
        let mut bufs = buffers.lock().unwrap();
        let Some(entry) = bufs.get_mut(&key) else {
            return vec![event];
        };
        if entry.origin.is_none() {
            return vec![event];
        }

        if entry.data.len().saturating_add(raw_data.len()) > MAX_ASSEMBLY_BYTES {
            let mut removed = bufs.remove(&key).expect("entry was just checked");
            drop(bufs);
            let mut out = Vec::with_capacity(2);
            if let Some(origin) = removed.origin.take()
                && !removed.data.is_empty()
            {
                out.push(synthesize_request(
                    &origin,
                    &removed.data,
                    Some("request exceeded the 64 KiB assembly cap"),
                ));
            }
            // The overflowing fragment is still captured output; never drop it.
            out.push(event);
            out
        } else {
            entry.data.extend_from_slice(raw_data.as_bytes());
            Vec::new()
        }
    }
}

/// Release every request still waiting for a response at end of input.
///
/// These are diagnostics, not parseable requests: they are marked `partial`
/// so HTTPParser/SSEProcessor skip them, but FileLogger and the raw output
/// still see the captured bytes instead of losing them silently.
fn flush_incomplete(buffers: &SessionBuffers) -> Vec<Event> {
    let mut entries: Vec<(ConnKey, ConnBuf)> = {
        let mut bufs = buffers.lock().unwrap();
        bufs.drain().collect()
    };
    entries.sort_by_key(|(key, _)| *key);

    let mut out = Vec::new();
    for (_, mut entry) in entries {
        if entry.data.is_empty() {
            continue;
        }
        if let Some(origin) = entry.origin.take() {
            out.push(synthesize_request(
                &origin,
                &entry.data,
                Some("stream ended before the response arrived"),
            ));
        }
    }
    out
}

#[async_trait::async_trait]
impl Analyzer for ConnectionBuffer {
    async fn process(&mut self, stream: EventStream) -> Result<EventStream, AnalyzerError> {
        let buffers = Arc::clone(&self.buffers);
        let processed = async_stream::stream! {
            let mut input = stream;
            while let Some(event) = input.next().await {
                for event in process_event(&buffers, event) {
                    yield event;
                }
            }
            for event in flush_incomplete(&buffers) {
                yield event;
            }
        };

        Ok(Box::pin(processed))
    }

    fn name(&self) -> &str {
        "ConnectionBuffer"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::stream;

    fn ssl_event(tid: u64, ssl_ptr: u64, data: &str) -> Event {
        Event::new_with_timestamp(
            1,
            "ssl".to_string(),
            42,
            "node".to_string(),
            json!({ "tid": tid, "ssl_ptr": ssl_ptr, "data": data }),
        )
    }

    /// Two connections multiplexed onto ONE tid (Node's event loop) must not
    /// have their request bodies concatenated. Before the fix, both fragments
    /// accumulated into the same `tid` bucket.
    #[tokio::test]
    async fn concurrent_connections_do_not_mix() {
        let mut cb = ConnectionBuffer::new();
        let events = vec![
            ssl_event(1, 0xAAA, "POST /a HTTP/1.1\r\nHost: x\r\n\r\n{\"a\""),
            ssl_event(1, 0xBBB, "POST /b HTTP/1.1\r\nHost: y\r\n\r\n{\"b\""),
            ssl_event(1, 0xAAA, "HTTP/1.1 200 OK\r\n\r\n"),
        ];
        let out: Vec<Event> = cb
            .process(Box::pin(stream::iter(events)))
            .await
            .unwrap()
            .collect()
            .await;

        let emitted: Vec<&str> = out
            .iter()
            .filter(|e| e.data.get("partial").and_then(Value::as_bool) != Some(true))
            .filter_map(|e| e.data.get("data").and_then(Value::as_str))
            .filter(|d| d.contains("POST"))
            .collect();

        assert_eq!(emitted.len(), 1, "exactly one synthesized request expected");
        assert!(emitted[0].contains("/a"), "must be connection A's request");
        assert!(!emitted[0].contains("/b"), "connection B must not leak in");

        // Connection B never received a response. It must surface as an
        // incomplete diagnostic at end of input, not vanish.
        let flushed: Vec<&str> = out
            .iter()
            .filter(|e| e.data.get("partial").and_then(Value::as_bool) == Some(true))
            .filter_map(|e| e.data.get("data").and_then(Value::as_str))
            .collect();
        assert_eq!(flushed.len(), 1, "B must be released at end of input");
        assert!(flushed[0].contains("/b"));
        assert!(!flushed[0].contains("/a"));
    }

    /// Response body fragments (SSE `data:` chunks, chunked-size lines) do
    /// NOT start with `HTTP/`. Before the state machine, they were folded
    /// into the next request's body — this is what real OpenClaw captures
    /// showed (only 2 of 6 synthesized requests parsed as JSON).
    #[tokio::test]
    async fn response_body_fragments_do_not_pollute_next_request() {
        let mut cb = ConnectionBuffer::new();
        let events = vec![
            ssl_event(1, 0xAAA, "POST /one HTTP/1.1\r\nHost: x\r\n\r\n{\"n\":1}"),
            ssl_event(1, 0xAAA, "HTTP/1.1 200 OK\r\n\r\n"),
            ssl_event(1, 0xAAA, "data: {\"chunk\":1}\r\n\r\n"),
            ssl_event(1, 0xAAA, "14a\r\n\r\ndata: {\"chunk\":2}\r\n\r\n"),
            ssl_event(1, 0xAAA, "POST /two HTTP/1.1\r\nHost: x\r\n\r\n{\"n\":2}"),
            ssl_event(1, 0xAAA, "HTTP/1.1 200 OK\r\n\r\n"),
        ];
        let out: Vec<Event> = cb
            .process(Box::pin(stream::iter(events)))
            .await
            .unwrap()
            .collect()
            .await;

        let emitted: Vec<String> = out
            .iter()
            .filter_map(|e| {
                e.data
                    .get("data")
                    .and_then(|v| v.as_str())
                    .map(String::from)
            })
            .filter(|d| is_request_start(d))
            .collect();

        assert_eq!(emitted.len(), 2, "two requests should be synthesized");
        assert!(emitted[0].contains("/one"));
        assert!(
            !emitted[0].contains("chunk"),
            "response body must not leak into request 1"
        );
        assert!(emitted[1].contains("/two"));
        assert!(
            !emitted[1].contains("chunk"),
            "response body must not leak into request 2"
        );
    }

    /// Without ssl_ptr (e.g. older captures), fall back to tid so behaviour
    /// is byte-for-byte identical to before.
    #[tokio::test]
    async fn falls_back_to_tid_when_ssl_ptr_missing() {
        let mut cb = ConnectionBuffer::new();
        let ev = |data: &str| {
            Event::new_with_timestamp(
                1,
                "ssl".to_string(),
                42,
                "node".to_string(),
                json!({ "tid": 7, "data": data }),
            )
        };
        let events = vec![
            ev("POST /c HTTP/1.1\r\nHost: z\r\n\r\n{\"c\""),
            ev("HTTP/1.1 200 OK\r\n\r\n"),
        ];
        let out: Vec<Event> = cb
            .process(Box::pin(stream::iter(events)))
            .await
            .unwrap()
            .collect()
            .await;
        let emitted: Vec<String> = out
            .iter()
            .filter_map(|e| {
                e.data
                    .get("data")
                    .and_then(|v| v.as_str())
                    .map(String::from)
            })
            .filter(|d| d.contains("POST"))
            .collect();
        assert_eq!(emitted.len(), 1);
        assert!(emitted[0].contains("/c"));
    }

    #[test]
    fn pending_request_capacity_releases_the_oldest_observation() {
        let buffers = Arc::new(Mutex::new(HashMap::new()));
        let mut released = Vec::new();
        for pid in 1..=65 {
            let event = Event::new_with_timestamp(
                pid as u64,
                "ssl".into(),
                pid,
                "agent".into(),
                json!({"pid":pid, "tid":1, "ssl_ptr":1, "function":"WRITE/SEND",
                    "data":"POST /mcp HTTP/1.1\r\nContent-Length: 100\r\n\r\n"}),
            );
            released.extend(process_event(&buffers, event));
        }
        assert_eq!(buffers.lock().unwrap().len(), 64);
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].pid, 1);
        assert_eq!(released[0].data["partial"], true);
        assert_eq!(released[0].data["decode_status"], "incomplete");
    }
}
