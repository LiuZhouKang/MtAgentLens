// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Assemble process-probe `NETWORK_PAYLOAD` fragments into complete HTTP/1.x
//! messages.
//!
//! The process probe emits one event per send/recv syscall; a response body
//! (especially a chunked SSE body) is therefore split across events, and only
//! the first event contains the HTTP head. `HTTPParser` cannot turn such
//! fragments into a complete message by itself. This analyzer buffers per
//! `(pid, host, port, direction)`, uses the shared normalize framing helpers to
//! decide completion, and emits one synthetic process event carrying the
//! decoded plaintext message. Raw fragments are emitted immediately with
//! `partial=true` so the log still contains every captured byte.

use std::collections::HashMap;

use async_trait::async_trait;
use futures::stream::StreamExt;
use serde_json::{Value, json};

use crate::framework::core::Event;
use crate::framework::normalize::{
    FrameKind, decode_message, framing_of, message_complete, rebuild_plaintext, split_head,
};
use crate::framework::runners::EventStream;

use super::{Analyzer, AnalyzerError};

const MAX_CONNECTION_BYTES: usize = 16 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 128;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct ConnectionKey {
    pid: u32,
    host: String,
    port: u16,
    recv_dir: bool,
}

struct Connection {
    buffer: Vec<u8>,
    pending: Vec<Event>,
    kind: Option<FrameKind>,
    last_timestamp_ns: u64,
}

impl Connection {
    fn new(event: &Event) -> Self {
        Self {
            buffer: Vec::new(),
            pending: Vec::new(),
            kind: None,
            last_timestamp_ns: event.timestamp,
        }
    }
}

/// Buffer process network fragments until one HTTP/1.x message is complete.
#[derive(Default)]
pub struct ProcessPayloadAssembler {
    connections: HashMap<ConnectionKey, Connection>,
}

impl ProcessPayloadAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one event; return everything that should continue downstream.
    pub fn push_event(&mut self, event: Event) -> Vec<Event> {
        let Some(key) = process_key(&event) else {
            return vec![event];
        };

        // A truncated capture cannot become a truthful complete message. Pass
        // the bytes through untouched rather than inventing an ending.
        if event
            .data
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return vec![event];
        }

        let Some(raw) = event.data.get("data").and_then(Value::as_str) else {
            return vec![event];
        };

        // A new stream must start with an HTTP head; continuation fragments
        // are accepted only when a connection is already buffering them.
        if !self.connections.contains_key(&key)
            && !super::http_parser::HTTPParser::is_http_data(raw)
        {
            return vec![event];
        }

        if self.connections.len() >= MAX_CONNECTIONS
            && !self.connections.contains_key(&key)
            && let Some(oldest) = self
                .connections
                .iter()
                .min_by_key(|(_, connection)| connection.last_timestamp_ns)
                .map(|(key, _)| key.clone())
            && let Some(connection) = self.connections.remove(&oldest)
        {
            let mut out = connection.pending;
            out.push(event);
            return out;
        }

        let connection = self
            .connections
            .entry(key.clone())
            .or_insert_with(|| Connection::new(&event));
        connection.last_timestamp_ns = event.timestamp;
        connection.pending.push(event.clone());
        connection.buffer.extend_from_slice(raw.as_bytes());

        if connection.buffer.len() > MAX_CONNECTION_BYTES {
            let connection = self.connections.remove(&key).expect("connection exists");
            return connection.pending;
        }

        // Keep raw bytes observable for FileLogger and diagnostics. The
        // synthetic complete event is the only one HTTPParser consumes.
        let mut partial = event;
        if let Some(object) = partial.data.as_object_mut() {
            object.insert("partial".to_string(), Value::Bool(true));
        }

        let mut out = vec![partial];
        out.extend(self.advance(key));
        out
    }

    fn advance(&mut self, key: ConnectionKey) -> Vec<Event> {
        let mut out = Vec::new();
        loop {
            let Some(mut connection) = self.connections.remove(&key) else {
                return out;
            };

            if connection.kind.is_none() {
                match split_head(&connection.buffer) {
                    Err(crate::framework::normalize::DecodeError::IncompleteHead) => {
                        self.connections.insert(key.clone(), connection);
                        return out;
                    }
                    Err(_) => {
                        out.extend(connection.pending);
                        return out;
                    }
                    Ok(head) => match framing_of(&head) {
                        Ok(FrameKind::Unframed) => {
                            // Connection-close framing has no knowable end;
                            // emit the raw fragments rather than guessing.
                            out.extend(connection.pending);
                            return out;
                        }
                        Ok(kind) => connection.kind = Some(kind),
                        Err(_) => {
                            out.extend(connection.pending);
                            return out;
                        }
                    },
                }
            }

            let Some(kind) = connection.kind else {
                self.connections.insert(key.clone(), connection);
                return out;
            };
            let end = match message_complete(&connection.buffer, kind) {
                Ok(Some(end)) => end,
                Ok(None) => {
                    self.connections.insert(key.clone(), connection);
                    return out;
                }
                Err(_) => {
                    out.extend(connection.pending);
                    return out;
                }
            };
            if end == 0 || end > connection.buffer.len() {
                out.extend(connection.pending);
                return out;
            }

            let decoded = match decode_message(&connection.buffer[..end]) {
                Ok(decoded) => decoded,
                Err(_) => {
                    out.extend(connection.pending);
                    return out;
                }
            };
            let plaintext = rebuild_plaintext(&decoded);
            let mut assembled = match connection.pending.first() {
                Some(first) => first.clone(),
                None => return out,
            };
            if let Some(object) = assembled.data.as_object_mut() {
                object.insert(
                    "data".to_string(),
                    Value::String(String::from_utf8_lossy(&plaintext).into_owned()),
                );
                object.insert("assembled".to_string(), Value::Bool(true));
                object.insert(
                    "assembled_frames".to_string(),
                    json!(connection.pending.len()),
                );
            }
            out.push(assembled);

            connection.buffer.drain(..end);
            connection.pending.clear();
            if connection.buffer.is_empty() {
                return out;
            }
            // A pipelined second message starts a fresh head/framing cycle.
            connection.kind = None;
            self.connections.insert(key.clone(), connection);
        }
    }
}

fn process_key(event: &Event) -> Option<ConnectionKey> {
    if event.source != "process"
        || event.data.get("event").and_then(Value::as_str) != Some("NETWORK_PAYLOAD")
    {
        return None;
    }
    let net = event.data.get("net_op")?.as_object()?;
    if net.get("family").and_then(Value::as_str) != Some("AF_INET") {
        return None;
    }
    Some(ConnectionKey {
        pid: event.pid,
        host: net.get("host")?.as_str()?.to_string(),
        port: u16::try_from(net.get("port")?.as_u64()?).ok()?,
        recv_dir: net.get("recv_dir")?.as_bool()?,
    })
}

#[async_trait]
impl Analyzer for ProcessPayloadAssembler {
    async fn process(&mut self, stream: EventStream) -> Result<EventStream, AnalyzerError> {
        // `EventStream` is a `'static` stream object, so the closure cannot
        // borrow `self`. Move the connection table into shared state; the
        // synchronous push below never holds the lock across an await.
        let state = std::sync::Arc::new(std::sync::Mutex::new(std::mem::take(self)));
        let processed = stream.flat_map(move |event| {
            let mut assembler = state.lock().expect("process payload assembler poisoned");
            let output = assembler.push_event(event);
            futures::stream::iter(output)
        });
        Ok(Box::pin(processed))
    }

    fn name(&self) -> &str {
        "process_payload_assembler"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload(pid: u32, data: &str, recv_dir: bool) -> Event {
        Event::new_with_timestamp(
            1,
            "process".into(),
            pid,
            "python".into(),
            json!({
                "event": "NETWORK_PAYLOAD",
                "net_op": {"family": "AF_INET", "host": "127.0.0.1", "port": 3425, "recv_dir": recv_dir},
                "data": data,
            }),
        )
    }

    #[test]
    fn assembles_chunked_response_fragments() {
        let mut assembler = ProcessPayloadAssembler::new();
        let first = payload(
            7,
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/event-stream\r\n\r\n5\r\nhello\r\n",
            true,
        );
        let second = payload(7, "6\r\n world\r\n0\r\n\r\n", true);
        let mut out = assembler.push_event(first);
        out.extend(assembler.push_event(second));
        let assembled: Vec<_> = out
            .iter()
            .filter(|event| event.data.get("assembled").is_some())
            .collect();
        assert_eq!(assembled.len(), 1, "{out:?}");
        let body = assembled[0].data["data"].as_str().expect("assembled body");
        assert!(body.contains("HTTP/1.1 200 OK"), "{body}");
        assert!(body.contains("hello world"), "{body}");
        assert!(!body.contains("5\r\nhello"), "{body}");
        assert_eq!(assembled[0].data["assembled_frames"], 2);
    }

    #[test]
    fn non_http_payload_passes_through() {
        let mut assembler = ProcessPayloadAssembler::new();
        let out = assembler.push_event(payload(7, "not http", true));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].data["event"], "NETWORK_PAYLOAD");
        assert!(out[0].data.get("partial").is_none());
    }
}
