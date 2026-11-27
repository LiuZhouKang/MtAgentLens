// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 eunomia-bpf org.

//! HTTP/1.x message parser.
//!
//! The start line and header list are parsed by `httparse` (MIT OR Apache-2.0)
//! instead of the previous hand-rolled `\r\n` splitting, so header folding,
//! trailing whitespace and oversized header lists are handled by a parser that
//! is fuzzed upstream. The resulting `HTTPEvent` shape is unchanged: the same
//! `first_line` / `method` / `path` / `protocol` / `status_code` / `headers` /
//! `body` / `total_size` fields are produced from the same bytes.
//!
//! HTTP/2 plaintext is *not* HTTP/1.x and is never guessed at here: the preface
//! and h2-frame-looking captures are routed to `analyzers::http2` before this
//! parser runs, and this module refuses them defensively as well.

use super::event::HTTPEvent;
use super::{Analyzer, AnalyzerError};
use crate::framework::core::Event;
use crate::framework::runners::EventStream;
use async_trait::async_trait;
use futures::stream::StreamExt;
use std::collections::HashMap;

/// Upper bound on one HTTP/1.x header list. `httparse` reports
/// `TooManyHeaders` past this, which is treated as "not a complete message"
/// (the event passes through untouched) rather than as an error.
const MAX_H1_HEADERS: usize = 128;

/// HTTP Parser Analyzer that parses SSL traffic into HTTP requests/responses
pub struct HTTPParser {
    /// Flag to include raw data in parsed events (default: true)
    include_raw_data: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HTTPMessageType {
    Request,
    Response,
}

/// Parsed HTTP message
#[derive(Clone, Debug)]
pub struct HTTPMessage {
    pub message_type: HTTPMessageType,
    pub first_line: String,
    pub headers: HashMap<String, String>,
    pub body: Option<String>,
    pub raw_data: String,
    // Request-specific fields
    pub method: Option<String>,
    pub path: Option<String>,
    pub protocol: Option<String>,
    // Response-specific fields
    pub status_code: Option<u16>,
    pub status_text: Option<String>,
}

impl HTTPParser {
    /// Create a new HTTPParser with default settings (raw data included)
    pub fn new() -> Self {
        HTTPParser {
            include_raw_data: true,
        }
    }

    /// Disable raw data inclusion
    pub fn disable_raw_data(mut self) -> Self {
        self.include_raw_data = false;
        self
    }

    /// Check if SSL data contains HTTP/1.x protocol data.
    ///
    /// HTTP/2 plaintext (preface or frame-looking binary) returns `false` so
    /// the H2 shadow parser owns it, never this line-oriented parser.
    pub fn is_http_data(data: &str) -> bool {
        if super::http2::looks_like_http2_start(data.as_bytes()) {
            return false;
        }

        // Look for HTTP patterns
        let has_http_request = data.contains("HTTP/1.")
            && (data.contains("GET ")
                || data.contains("POST ")
                || data.contains("PUT ")
                || data.contains("DELETE ")
                || data.contains("HEAD ")
                || data.contains("OPTIONS ")
                || data.contains("PATCH "));

        let has_http_response = data.starts_with("HTTP/1.") || data.contains("\r\nHTTP/1.");

        // Look for common HTTP headers
        let has_http_headers = data.contains("Content-Type:")
            || data.contains("content-type:")
            || data.contains("Host:")
            || data.contains("host:")
            || data.contains("User-Agent:")
            || data.contains("user-agent:");

        has_http_request || has_http_response || has_http_headers
    }

    /// Parse HTTP message from accumulated data.
    ///
    /// Returns `None` when the head is incomplete or not an HTTP/1.x message;
    /// an incomplete head must not be reported as a complete request/response.
    pub fn parse_http_message(data: &str) -> Option<HTTPMessage> {
        if super::http2::looks_like_http2_start(data.as_bytes()) {
            return None;
        }

        let bytes = data.as_bytes();
        // Keep the start line byte-identical to the wire: the old parser split
        // on the first `\r\n`, and downstream filters match on it.
        let first_line_end = bytes
            .windows(2)
            .position(|window| window == b"\r\n")
            .unwrap_or(bytes.len());
        if first_line_end == 0 {
            return None;
        }
        let first_line = data.get(..first_line_end)?.to_string();

        let mut header_storage = [httparse::EMPTY_HEADER; MAX_H1_HEADERS];
        let mut headers = HashMap::new();
        let (message_type, method, path, protocol, status_code, status_text, head_len) =
            if first_line.starts_with("HTTP/") {
                let mut response = httparse::Response::new(&mut header_storage);
                let status = response.parse(bytes).ok()?;
                let head_len = match status {
                    httparse::Status::Complete(len) => len,
                    httparse::Status::Partial => return None,
                };
                let protocol = response.version.map(|version| format!("HTTP/1.{version}"));
                let status_code = response.code;
                let status_text = response.reason.map(str::to_string);
                collect_headers(&mut headers, response.headers);
                (
                    HTTPMessageType::Response,
                    None,
                    None,
                    protocol,
                    status_code,
                    status_text,
                    head_len,
                )
            } else {
                let mut request = httparse::Request::new(&mut header_storage);
                let status = request.parse(bytes).ok()?;
                let head_len = match status {
                    httparse::Status::Complete(len) => len,
                    httparse::Status::Partial => return None,
                };
                if request.method.is_none() || request.path.is_none() {
                    return None;
                }
                let method = request.method.map(str::to_string);
                let path = request.path.map(str::to_string);
                let protocol = request.version.map(|version| format!("HTTP/1.{version}"));
                collect_headers(&mut headers, request.headers);
                (
                    HTTPMessageType::Request,
                    method,
                    path,
                    protocol,
                    None,
                    None,
                    head_len,
                )
            };

        // Everything past the head is the body, byte-for-byte (the old
        // split/join over `\r\n` was an identity transform). A chunked body
        // is decoded here so downstream SSE/CallObservation sees content, not
        // chunk-size framing; incomplete chunk sequences stay raw.
        let body = if head_len < bytes.len() {
            let body_content = String::from_utf8_lossy(&bytes[head_len..]).into_owned();
            if body_content.trim().is_empty() {
                None
            } else {
                let is_chunked = headers
                    .get("transfer-encoding")
                    .is_some_and(|value| value.to_ascii_lowercase().contains("chunked"));
                Some(if is_chunked {
                    Self::decode_chunked_body(&body_content).unwrap_or(body_content)
                } else {
                    body_content
                })
            }
        } else {
            None
        };

        Some(HTTPMessage {
            message_type,
            first_line,
            headers,
            body,
            raw_data: data.to_string(),
            method,
            path,
            protocol,
            status_code,
            status_text,
        })
    }

    /// Decode an HTTP/1.1 chunked body. Returns `None` for an incomplete or
    /// malformed chunk sequence; callers keep the raw body in that case rather
    /// than silently dropping evidence.
    fn decode_chunked_body(raw: &str) -> Option<String> {
        let bytes = raw.as_bytes();
        let mut pos = 0usize;
        let mut out = String::new();
        loop {
            let line_end = bytes[pos..]
                .windows(2)
                .position(|window| window == b"\r\n")?
                + pos;
            let size_text = std::str::from_utf8(&bytes[pos..line_end]).ok()?;
            let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
            pos = line_end + 2;
            if size == 0 {
                // Trailer section (if any) must end with CRLF; the decoded body
                // is complete regardless of trailer count.
                return Some(out);
            }
            let end = pos.checked_add(size)?;
            if end > bytes.len() {
                return None;
            }
            out.push_str(std::str::from_utf8(&bytes[pos..end]).ok()?);
            pos = end;
            if !bytes[pos..].starts_with(b"\r\n") {
                return None;
            }
            pos += 2;
        }
    }

    /// Create HTTP event from parsed message
    fn create_http_event(
        tid: u64,
        parsed_message: HTTPMessage,
        original_event: &Event,
        include_raw_data: bool,
        original_source: &str,
    ) -> Event {
        let message_type_str = match parsed_message.message_type {
            HTTPMessageType::Request => "request",
            HTTPMessageType::Response => "response",
        };

        // Determine content properties
        let content_length = parsed_message
            .headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok());
        let is_chunked = parsed_message
            .headers
            .get("transfer-encoding")
            .map(|v| v.to_lowercase().contains("chunked"))
            .unwrap_or(false);
        let has_body = parsed_message.body.is_some();

        // Calculate total size from parsed components
        let total_size = parsed_message.first_line.len() +
            parsed_message.headers.iter().map(|(k, v)| k.len() + v.len() + 4).sum::<usize>() + // +4 for ": \r\n"
            parsed_message.body.as_ref().map(|b| b.len()).unwrap_or(0) +
            4; // +4 for \r\n\r\n separator

        let mut http_event = HTTPEvent::new(
            tid,
            message_type_str.to_string(),
            parsed_message.first_line,
            parsed_message.method,
            parsed_message.path,
            parsed_message.protocol,
            parsed_message.status_code,
            parsed_message.status_text,
            parsed_message.headers,
            parsed_message.body,
            total_size,
            has_body,
            is_chunked,
            content_length,
            original_source.to_string(),
        );

        // Include raw data if requested
        if include_raw_data {
            http_event = http_event.with_raw_data(parsed_message.raw_data);
        }

        http_event.to_event(original_event)
    }

    /// Handle SSL events (HTTP request/response data)
    fn handle_ssl_event(event: Event, include_raw_data: bool) -> Option<Event> {
        let ssl_data = &event.data;

        let data_str = match ssl_data.get("data").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => return Some(event),
        };

        // Only process if it's HTTP data AND can be parsed as a complete HTTP message
        if Self::is_http_data(data_str)
            && let Some(parsed_message) = Self::parse_http_message(data_str)
        {
            let tid = ssl_data.get("tid").and_then(|v| v.as_u64()).unwrap_or(0);
            return Some(Self::create_http_event(
                tid,
                parsed_message,
                &event,
                include_raw_data,
                "ssl",
            ));
        }

        // If not parseable as HTTP, pass through original event
        Some(event)
    }

    /// Handle a process-probe `NETWORK_PAYLOAD` carrying plaintext HTTP.
    ///
    /// Agents that talk to a local gateway (e.g. magpie at `127.0.0.1:3425`)
    /// or any plaintext HTTP service never traverse `SSL_read`/`SSL_write`, so
    /// the TLS-only parser could not see their request/response objects. The
    /// process probe already records the loopback payload; parse it with the
    /// same HTTP/1.x parser and keep `original_source=process` for provenance.
    /// Non-HTTP payloads pass through untouched.
    fn handle_process_payload(event: Event, include_raw_data: bool) -> Option<Event> {
        if event.data.get("event").and_then(serde_json::Value::as_str) != Some("NETWORK_PAYLOAD") {
            return Some(event);
        }
        if event
            .data
            .get("partial")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            return Some(event);
        }
        let data_str = match event.data.get("data").and_then(serde_json::Value::as_str) {
            Some(value) => value,
            None => return Some(event),
        };
        if !Self::is_http_data(data_str) {
            return Some(event);
        }
        let parsed_message = match Self::parse_http_message(data_str) {
            Some(message) => message,
            None => return Some(event),
        };
        let tid = event.pid as u64;
        Some(Self::create_http_event(
            tid,
            parsed_message,
            &event,
            include_raw_data,
            "process",
        ))
    }
}

impl Default for HTTPParser {
    fn default() -> Self {
        Self::new()
    }
}

fn collect_headers(headers: &mut HashMap<String, String>, parsed: &[httparse::Header<'_>]) {
    for header in parsed {
        let name = header.name.trim().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let value = String::from_utf8_lossy(header.value).trim().to_string();
        headers.insert(name, value);
    }
}

#[async_trait]
impl Analyzer for HTTPParser {
    async fn process(&mut self, stream: EventStream) -> Result<EventStream, AnalyzerError> {
        let include_raw_data = self.include_raw_data;

        let processed_stream = stream.filter_map(move |event| {
            async move {
                // Only process SSL events. SSE-processed events (source="sse_processor")
                // are passed through for CausalTraceAnalyzer to extract tool_use intents.
                if event.source == "ssl" {
                    // A raw fragment that PayloadNormalizer is buffering must
                    // not be parsed as a complete message; the decoded
                    // replacement arrives once the response is complete.
                    if event.data.get("partial").and_then(|value| value.as_bool()) == Some(true) {
                        return Some(event);
                    }
                    // HTTP/2 plaintext is owned by the shadow parser; its raw
                    // frames must never be interpreted as HTTP/1.x lines.
                    if event.data.get("transport").and_then(|value| value.as_str()) == Some("h2") {
                        return Some(event);
                    }
                    Self::handle_ssl_event(event, include_raw_data)
                } else if event.source == "process" {
                    Self::handle_process_payload(event, include_raw_data)
                } else {
                    Some(event) // Pass through other events
                }
            }
        });

        Ok(Box::pin(processed_stream))
    }

    fn name(&self) -> &str {
        "HTTPParser"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(data: &str) -> Option<HTTPMessage> {
        HTTPParser::parse_http_message(data)
    }

    #[test]
    fn parses_request_start_line_and_headers() {
        let message = parse(
            "POST /v1/messages?beta=true HTTP/1.1\r\nHost: api.anthropic.com\r\nContent-Length: 5\r\n\r\nhello",
        )
        .expect("complete request must parse");
        assert_eq!(message.message_type, HTTPMessageType::Request);
        assert_eq!(message.method.as_deref(), Some("POST"));
        assert_eq!(message.path.as_deref(), Some("/v1/messages?beta=true"));
        assert_eq!(message.protocol.as_deref(), Some("HTTP/1.1"));
        assert_eq!(
            message.headers.get("host").map(String::as_str),
            Some("api.anthropic.com")
        );
        assert_eq!(message.body.as_deref(), Some("hello"));
        assert_eq!(message.first_line, "POST /v1/messages?beta=true HTTP/1.1");
    }

    #[test]
    fn parses_response_status_and_body() {
        let message = parse(
            "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\n\r\n{\"error\":\"rate\"}",
        )
        .expect("complete response must parse");
        assert_eq!(message.message_type, HTTPMessageType::Response);
        assert_eq!(message.status_code, Some(429));
        assert_eq!(message.status_text.as_deref(), Some("Too Many Requests"));
        assert_eq!(message.protocol.as_deref(), Some("HTTP/1.1"));
        assert_eq!(
            message.headers.get("content-type").map(String::as_str),
            Some("application/json")
        );
        assert_eq!(message.body.as_deref(), Some("{\"error\":\"rate\"}"));
    }

    #[test]
    fn incomplete_head_is_not_reported_as_a_message() {
        assert!(parse("HTTP/1.1 200 OK\r\nContent-Len").is_none());
        assert!(parse("GET /part").is_none());
    }

    #[test]
    fn non_http_payloads_are_not_parsed() {
        assert!(parse("{\"json\":true}").is_none());
        assert!(parse("data: {\"x\":1}\n\n").is_none());
    }

    #[test]
    fn http2_preface_and_frames_are_never_h1() {
        let preface = "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
        assert!(!HTTPParser::is_http_data(preface));
        assert!(parse(preface).is_none());

        let settings = [0u8, 0, 6, 4, 0, 0, 0, 0, 0];
        let text = String::from_utf8_lossy(&settings).into_owned();
        assert!(!HTTPParser::is_http_data(&text));
        assert!(parse(&text).is_none());
    }

    #[test]
    fn analyzer_wraps_the_parsed_message_in_the_existing_event_shape() {
        let raw = Event::new_with_timestamp(
            7,
            "ssl".into(),
            42,
            "curl".into(),
            json!({
                "function": "WRITE/SEND",
                "ssl_ptr": 4096,
                "data": "GET /health HTTP/1.1\r\nHost: example.test\r\n\r\n",
            }),
        );
        let parsed = HTTPParser::handle_ssl_event(raw, true).expect("event is kept");
        assert_eq!(parsed.source, "http_parser");
        assert_eq!(parsed.data["message_type"], "request");
        assert_eq!(parsed.data["method"], "GET");
        assert_eq!(parsed.data["path"], "/health");
        assert_eq!(parsed.data["has_body"], false);
        assert_eq!(parsed.data["captured_tls"]["ssl_ptr"], 4096);
    }

    #[test]
    fn process_network_payload_is_parsed_as_plaintext_http() {
        let raw = Event::new_with_timestamp(
            7,
            "process".into(),
            42,
            "python".into(),
            json!({
                "event": "NETWORK_PAYLOAD",
                "net_op": {"recv_dir": false, "family": "AF_INET", "host": "127.0.0.1", "port": 3425},
                "data": "POST /v1/messages?beta=true HTTP/1.1\r\nHost: 127.0.0.1:3425\r\nContent-Length: 2\r\n\r\n{}",
            }),
        );
        let parsed = HTTPParser::handle_process_payload(raw, true).expect("event is kept");
        assert_eq!(parsed.source, "http_parser");
        assert_eq!(parsed.data["message_type"], "request");
        assert_eq!(parsed.data["method"], "POST");
        assert_eq!(parsed.data["path"], "/v1/messages?beta=true");
        assert_eq!(parsed.data["original_source"], "process");
        assert_eq!(parsed.data["body"], "{}");
    }

    #[test]
    fn non_http_process_payload_passes_through_unchanged() {
        let raw = Event::new_with_timestamp(
            7,
            "process".into(),
            42,
            "python".into(),
            json!({
                "event": "NETWORK_PAYLOAD",
                "data": "not http at all",
            }),
        );
        let parsed = HTTPParser::handle_process_payload(raw, true).expect("event is kept");
        assert_eq!(parsed.source, "process");
        assert_eq!(parsed.data["event"], "NETWORK_PAYLOAD");
    }

    #[test]
    fn chunked_response_bodies_are_dechunked_before_projection() {
        let message = HTTPParser::parse_http_message(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/event-stream\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n",
        )
        .expect("complete chunked response must parse");
        assert_eq!(message.body.as_deref(), Some("hello world"));
    }
}
