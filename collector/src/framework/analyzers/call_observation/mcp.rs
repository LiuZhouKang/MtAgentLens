// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! MCP JSON-RPC metadata and bounded stdio framing.
//!
//! Only structural JSON-RPC 2.0 messages become observations. Request params,
//! response results and error messages are never copied into the annotation.
//! Stdio state is keyed by `(pid, fd, direction, fd_target)` and is bounded by
//! frame, stream, total-buffer and idle limits. A truncated, copy-failed,
//! redaction-limited or lifecycle event clears the affected residue instead of
//! splicing it into a later valid message.

use super::types::{
    CallKind, CallObservation, CallProtocol, CallStatus, Diagnostic, Issues, RpcId, RpcIdType,
    arguments_digest, optional_string, push_unique,
};
use crate::framework::core::Event;
use serde_json::Value;
use std::collections::HashMap;

pub(crate) const MAX_PARSE_BYTES: usize = 2 * 1024 * 1024;
pub(super) const MAX_STDIO_FRAME_BYTES: usize = 256 * 1024;
pub(super) const MAX_STREAMS: usize = 64;
const MAX_TOTAL_BUFFERED: usize = 4 * 1024 * 1024;
const STREAM_TIMEOUT_NS: u64 = 60_000_000_000;

pub(crate) fn from_http_event(
    event: &Event,
    out: &mut Vec<CallObservation>,
    issues: &mut Issues,
) -> bool {
    let data = &event.data;
    let Some(body) = data.get("body").and_then(Value::as_str) else {
        return false;
    };
    if body.len() > MAX_PARSE_BYTES {
        if looks_like_json_rpc(body) {
            issues.limit = true;
            return true;
        }
        return false;
    }
    let parsed: Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(_) => {
            if looks_like_json_rpc(body) {
                issues.invalid = true;
                return true;
            }
            return false;
        }
    };
    parse_json_rpc(&parsed, out, issues)
}

pub(crate) fn from_sse_event(
    event: &Event,
    out: &mut Vec<CallObservation>,
    issues: &mut Issues,
) -> bool {
    let Some(frames) = event.data.get("sse_events").and_then(Value::as_array) else {
        return false;
    };
    let mut recognized = false;
    for frame in frames {
        let data = frame.get("data").and_then(Value::as_str);
        if data.is_some_and(|text| text.len() > MAX_PARSE_BYTES) {
            issues.limit = true;
            continue;
        }
        let parsed = match frame.get("parsed_data") {
            Some(value) if !value.is_null() => Some(value.clone()),
            _ => data.and_then(|text| serde_json::from_str(text).ok()),
        };
        let Some(parsed) = parsed else {
            continue;
        };
        if contains_json_rpc(&parsed) {
            let before = out.len();
            recognized |= parse_json_rpc(&parsed, out, issues);
            for observation in out.iter_mut().skip(before) {
                observation.streaming = true;
            }
        }
    }
    recognized
}

fn contains_json_rpc(value: &Value) -> bool {
    match value {
        Value::Object(_) => is_json_rpc(value),
        Value::Array(items) => items.iter().any(is_json_rpc),
        _ => false,
    }
}

fn is_json_rpc(value: &Value) -> bool {
    value.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
}

fn looks_like_json_rpc(body: &str) -> bool {
    let prefix = body.get(..body.len().min(4096)).unwrap_or(body);
    let trimmed = prefix.trim_start();
    (trimmed.starts_with('{') || trimmed.starts_with('[')) && prefix.contains("\"jsonrpc\"")
}

/// Parse a top-level JSON-RPC message or batch. Returns whether the value was
/// structurally JSON-RPC; individual invalid messages are diagnosed.
fn parse_json_rpc(value: &Value, out: &mut Vec<CallObservation>, issues: &mut Issues) -> bool {
    if let Some(batch) = value.as_array() {
        let mut recognized = false;
        for item in batch {
            if is_json_rpc(item) {
                recognized = true;
                parse_message(item, out, issues);
            }
        }
        return recognized;
    }
    if !is_json_rpc(value) {
        return false;
    }
    parse_message(value, out, issues);
    true
}

fn parse_message(value: &Value, out: &mut Vec<CallObservation>, issues: &mut Issues) {
    let method = value.get("method");
    let has_result = value.get("result").is_some();
    let has_error = value.get("error").is_some_and(|error| !error.is_null());

    if let Some(method) = method {
        let Some(method) = optional_string(Some(method), issues) else {
            issues.invalid = true;
            return;
        };
        if has_result || has_error {
            issues.invalid = true;
            return;
        }
        match value.get("id") {
            None => {
                let mut observation = CallObservation::new(
                    CallProtocol::Mcp,
                    CallKind::McpNotification,
                    CallStatus::Observed,
                );
                observation.operation = Some(method.to_string());
                out.push(observation);
            }
            Some(Value::Null) => {
                // A method carrying an explicit null id is not a notification
                // and is not a valid JSON-RPC request.
                issues.invalid = true;
            }
            Some(id) => {
                let Some(rpc_id) = parse_rpc_id(id, issues) else {
                    return;
                };
                let mut observation = CallObservation::new(
                    CallProtocol::Mcp,
                    CallKind::McpRequest,
                    CallStatus::Observed,
                );
                observation.operation = Some(method.to_string());
                observation.rpc_id = Some(rpc_id);
                if method == "tools/call" {
                    if let Some(name) = value
                        .get("params")
                        .and_then(|params| params.get("name"))
                        .and_then(|name| optional_string(Some(name), issues))
                    {
                        push_unique(&mut observation.tool_names, name);
                    }
                    // Canonical dispatch-side digest: the only witness that
                    // may join this MCP call to a provider proposal.
                    observation.arguments_digest = arguments_digest(
                        value
                            .get("params")
                            .and_then(|params| params.get("arguments")),
                    );
                }
                out.push(observation);
            }
        }
        return;
    }

    if has_result == has_error {
        issues.invalid = true;
        return;
    }
    let Some(rpc_id) = value.get("id").and_then(|id| parse_rpc_id(id, issues)) else {
        issues.invalid = true;
        return;
    };
    let status = if has_error {
        CallStatus::Error
    } else {
        CallStatus::Completed
    };
    let mut observation = CallObservation::new(CallProtocol::Mcp, CallKind::McpResponse, status);
    observation.rpc_id = Some(rpc_id);
    out.push(observation);
}

fn parse_rpc_id(value: &Value, issues: &mut Issues) -> Option<RpcId> {
    match value {
        Value::String(value) => Some(RpcId {
            r#type: RpcIdType::String,
            value: value.clone(),
        }),
        Value::Number(number) => {
            let value = if let Some(value) = number.as_i64() {
                value.to_string()
            } else if let Some(value) = number.as_u64() {
                value.to_string()
            } else {
                issues.invalid = true;
                return None;
            };
            Some(RpcId {
                r#type: RpcIdType::Number,
                value,
            })
        }
        _ => {
            issues.invalid = true;
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StreamKey {
    pid: u32,
    fd: i64,
    direction: String,
    fd_target: Option<String>,
}

#[derive(Debug, Default)]
struct StreamState {
    buffer: Vec<u8>,
    last_seen_ns: u64,
}

#[derive(Debug, Default)]
pub(crate) struct StdioFramer {
    streams: HashMap<StreamKey, StreamState>,
    total_buffered: usize,
}

impl StdioFramer {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn observe(
        &mut self,
        event: &Event,
        out: &mut Vec<CallObservation>,
        issues: &mut Issues,
    ) {
        let data = &event.data;
        let Some(object) = data.as_object() else {
            return;
        };
        let direction = object
            .get("direction")
            .and_then(Value::as_str)
            .unwrap_or_default();

        if is_lifecycle(object, direction) {
            let pid = object
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok())
                .unwrap_or(event.pid);
            let before = self.streams.len();
            self.streams.retain(|key, _| key.pid != pid);
            self.total_buffered = self.streams.values().map(|state| state.buffer.len()).sum();
            if before != self.streams.len() {
                issues.note(Diagnostic::Incomplete);
            }
            return;
        }

        let lost = object
            .get("dropped_events")
            .and_then(Value::as_u64)
            .is_some_and(|value| value > 0)
            || object
                .get("lost_events")
                .and_then(Value::as_u64)
                .is_some_and(|value| value > 0)
            || object.get("lost").and_then(Value::as_bool) == Some(true)
            || object
                .get("health")
                .and_then(Value::as_str)
                .is_some_and(|health| {
                    health.eq_ignore_ascii_case("lost") || health.eq_ignore_ascii_case("degraded")
                });
        let capture_loss = object.get("event").and_then(Value::as_str) == Some("CAPTURE_HEALTH")
            && object
                .get("health")
                .and_then(|health| health.get("sources"))
                .and_then(Value::as_object)
                .is_some_and(|sources| {
                    sources.values().any(|row| {
                        row.get("lost")
                            .and_then(Value::as_u64)
                            .is_some_and(|lost| lost > 0)
                            || row.get("stdout_error").and_then(Value::as_bool) == Some(true)
                            || row
                                .get("stdout_skipped")
                                .and_then(Value::as_u64)
                                .is_some_and(|skipped| skipped > 0)
                    })
                });
        if capture_loss
            || direction.eq_ignore_ascii_case("LOST")
            || direction.eq_ignore_ascii_case("DROP")
            || direction.eq_ignore_ascii_case("DROPPED")
        {
            self.clear_all();
            issues.note(Diagnostic::Incomplete);
            return;
        }
        if lost {
            self.clear_all();
            issues.note(Diagnostic::Incomplete);
            return;
        }
        if direction.eq_ignore_ascii_case("STATS") {
            return;
        }

        let direction = direction.to_ascii_uppercase();
        if direction != "READ" && direction != "WRITE" {
            return;
        }

        let pid = object
            .get("pid")
            .and_then(Value::as_u64)
            .and_then(|pid| u32::try_from(pid).ok())
            .unwrap_or(event.pid);
        let Some(fd) = object.get("fd").and_then(Value::as_i64) else {
            issues.note(Diagnostic::Invalid);
            return;
        };
        let fd_target = match object.get("fd_target") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.clone()),
            Some(_) => {
                issues.note(Diagnostic::Invalid);
                return;
            }
        };
        let key = StreamKey {
            pid,
            fd,
            direction,
            fd_target,
        };

        let copy_failed = object.get("copy_failed").and_then(Value::as_bool) == Some(true);
        let truncated = object.get("truncated").and_then(Value::as_bool) == Some(true)
            || object
                .get("bytes_lost")
                .and_then(Value::as_u64)
                .is_some_and(|value| value > 0);
        if copy_failed || truncated {
            self.clear_key(&key);
            issues.note(Diagnostic::Incomplete);
            return;
        }

        let payload = match object.get("data") {
            None | Some(Value::Null) => {
                if object
                    .get("len")
                    .and_then(Value::as_u64)
                    .is_some_and(|value| value > 0)
                {
                    self.clear_key(&key);
                    issues.note(Diagnostic::Incomplete);
                }
                return;
            }
            Some(Value::String(value)) => value.clone(),
            Some(_) => {
                issues.note(Diagnostic::Invalid);
                return;
            }
        };
        if payload.len() > MAX_STDIO_FRAME_BYTES {
            self.clear_key(&key);
            issues.note(Diagnostic::Limit);
            return;
        }

        let now = event.timestamp;
        self.expire(now, issues);

        if !self.streams.contains_key(&key) && self.streams.len() >= MAX_STREAMS {
            self.evict_oldest();
            issues.note(Diagnostic::Limit);
        }

        let redacted = object.get("redaction").is_some();
        if redacted {
            // A redacted frame may be safe to parse on its own, but its bytes
            // must never complete an unredacted fragment from an earlier event.
            if self.clear_key(&key) {
                issues.note(Diagnostic::Invalid);
            }
        }

        if !self.streams.contains_key(&key) {
            self.streams.insert(
                key.clone(),
                StreamState {
                    buffer: Vec::new(),
                    last_seen_ns: now,
                },
            );
        }
        let stale = self.streams.get(&key).is_some_and(|state| {
            now < state.last_seen_ns || now.saturating_sub(state.last_seen_ns) >= STREAM_TIMEOUT_NS
        });
        if stale {
            self.clear_key(&key);
            issues.note(Diagnostic::Incomplete);
            self.streams.insert(
                key.clone(),
                StreamState {
                    buffer: Vec::new(),
                    last_seen_ns: now,
                },
            );
        }

        let Some(mut state) = self.streams.remove(&key) else {
            return;
        };
        self.total_buffered = self.total_buffered.saturating_sub(state.buffer.len());
        state.last_seen_ns = now;
        state.buffer.extend_from_slice(payload.as_bytes());
        self.total_buffered = self.total_buffered.saturating_add(state.buffer.len());

        while self.total_buffered > MAX_TOTAL_BUFFERED {
            issues.note(Diagnostic::Limit);
            if self.evict_oldest_for(&key) {
                break;
            }
        }
        if self.total_buffered > MAX_TOTAL_BUFFERED {
            // The just-appended stream alone exceeded the total budget. Drop
            // it (and say so) instead of keeping an unparseable reservation.
            self.total_buffered = self.total_buffered.saturating_sub(state.buffer.len());
            return;
        }

        let buffered_before_parse = state.buffer.len();
        let observations_before = out.len();
        let mut buffer = std::mem::take(&mut state.buffer);
        let mut discard_remainder = false;
        loop {
            while buffer
                .first()
                .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            {
                buffer.remove(0);
            }
            if buffer.is_empty() {
                break;
            }
            let first = buffer[0];
            if first == b'{' || first == b'[' {
                match parse_json_line(&mut buffer, out, issues) {
                    FrameProgress::Consumed => {}
                    FrameProgress::NeedMore => break,
                    FrameProgress::Limit => {
                        issues.limit = true;
                        buffer.clear();
                        break;
                    }
                    FrameProgress::Invalid => {
                        issues.invalid = true;
                        buffer.clear();
                        break;
                    }
                }
            } else if first.is_ascii_alphabetic() {
                match parse_content_length_frame(&mut buffer, out, issues) {
                    FrameProgress::Consumed => {}
                    FrameProgress::NeedMore => break,
                    FrameProgress::Limit => {
                        issues.limit = true;
                        buffer.clear();
                        break;
                    }
                    FrameProgress::Invalid => {
                        issues.invalid = true;
                        buffer.clear();
                        break;
                    }
                }
            } else {
                issues.invalid = true;
                buffer.clear();
                break;
            }
        }

        if redacted {
            // Redacted argument bytes are not the captured invocation, so a
            // digest over them would be a false proposal→dispatch witness.
            for observation in out.iter_mut().skip(observations_before) {
                observation.arguments_digest = None;
                for call in &mut observation.tool_calls {
                    call.arguments_digest = None;
                }
            }
        }
        if redacted && !buffer.is_empty() {
            // The redacted frame did not contain a complete message. Drop the
            // remainder rather than joining it to a later valid frame.
            issues.invalid = true;
            discard_remainder = true;
        }
        if discard_remainder {
            buffer.clear();
        }
        self.total_buffered = self
            .total_buffered
            .saturating_sub(buffered_before_parse)
            .saturating_add(buffer.len());
        state.buffer = buffer;
        if !state.buffer.is_empty() {
            issues.note(Diagnostic::Incomplete);
            self.streams.insert(key, state);
        }
    }

    fn expire(&mut self, now: u64, issues: &mut Issues) {
        let stale: Vec<StreamKey> = self
            .streams
            .iter()
            .filter(|(_, state)| now.saturating_sub(state.last_seen_ns) >= STREAM_TIMEOUT_NS)
            .map(|(key, _)| key.clone())
            .collect();
        for key in stale {
            self.clear_key(&key);
            issues.incomplete = true;
        }
    }

    fn clear_key(&mut self, key: &StreamKey) -> bool {
        match self.streams.remove(key) {
            Some(state) => {
                self.total_buffered = self.total_buffered.saturating_sub(state.buffer.len());
                true
            }
            None => false,
        }
    }

    fn clear_all(&mut self) {
        self.streams.clear();
        self.total_buffered = 0;
    }

    fn evict_oldest(&mut self) {
        let oldest = self
            .streams
            .iter()
            .min_by_key(|(_, state)| state.last_seen_ns)
            .map(|(key, _)| key.clone());
        if let Some(key) = oldest {
            self.clear_key(&key);
        }
    }

    /// Evict the oldest stream unless it is `keep`, whose just-appended frame
    /// produced the overflow. Returns true when nothing else can be evicted.
    fn evict_oldest_for(&mut self, keep: &StreamKey) -> bool {
        let oldest = self
            .streams
            .iter()
            .filter(|(key, _)| *key != keep)
            .min_by_key(|(_, state)| state.last_seen_ns)
            .map(|(key, _)| key.clone());
        match oldest {
            Some(key) => {
                self.clear_key(&key);
                false
            }
            None => true,
        }
    }
}

enum FrameProgress {
    Consumed,
    NeedMore,
    Invalid,
    Limit,
}

fn parse_json_line(
    buffer: &mut Vec<u8>,
    out: &mut Vec<CallObservation>,
    issues: &mut Issues,
) -> FrameProgress {
    let Some(position) = buffer.iter().position(|byte| *byte == b'\n') else {
        return if buffer.len() > MAX_STDIO_FRAME_BYTES {
            FrameProgress::Limit
        } else {
            FrameProgress::NeedMore
        };
    };
    if position > MAX_STDIO_FRAME_BYTES {
        return FrameProgress::Limit;
    }
    let mut line: Vec<u8> = buffer.drain(..=position).collect();
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line.is_empty() {
        return FrameProgress::Consumed;
    }
    let parsed: Value = match serde_json::from_slice(&line) {
        Ok(value) => value,
        Err(_) => {
            issues.invalid = true;
            return FrameProgress::Consumed;
        }
    };
    if parse_json_rpc(&parsed, out, issues) {
        return FrameProgress::Consumed;
    }
    if line.starts_with(b"{") || line.starts_with(b"[") {
        issues.invalid = true;
    }
    FrameProgress::Consumed
}

fn parse_content_length_frame(
    buffer: &mut Vec<u8>,
    out: &mut Vec<CallObservation>,
    issues: &mut Issues,
) -> FrameProgress {
    let Some((header_len, separator_len)) = header_terminator(buffer) else {
        return if buffer.len() > MAX_STDIO_FRAME_BYTES {
            FrameProgress::Limit
        } else {
            FrameProgress::NeedMore
        };
    };
    let header = &buffer[..header_len];
    let Some(length) = content_length(header) else {
        return FrameProgress::Invalid;
    };
    if length > MAX_STDIO_FRAME_BYTES {
        return FrameProgress::Limit;
    }
    let body_start = header_len + separator_len;
    if buffer.len() < body_start + length {
        return FrameProgress::NeedMore;
    }
    let body: Vec<u8> = buffer[body_start..body_start + length].to_vec();
    buffer.drain(..body_start + length);
    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            issues.invalid = true;
            return FrameProgress::Consumed;
        }
    };
    if !parse_json_rpc(&parsed, out, issues) {
        issues.invalid = true;
    }
    FrameProgress::Consumed
}

fn header_terminator(buffer: &[u8]) -> Option<(usize, usize)> {
    if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
        return Some((position, 4));
    }
    buffer
        .windows(2)
        .position(|window| window == b"\n\n")
        .map(|position| (position, 2))
}

fn content_length(header: &[u8]) -> Option<usize> {
    let header = String::from_utf8_lossy(header);
    for line in header.split(['\r', '\n']) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            return value.trim().parse().ok();
        }
    }
    None
}

pub(super) fn is_lifecycle(object: &serde_json::Map<String, Value>, direction: &str) -> bool {
    let lifecycle =
        |value: &str| value.eq_ignore_ascii_case("EXIT") || value.eq_ignore_ascii_case("EXEC");
    lifecycle(direction)
        || object
            .get("event")
            .and_then(Value::as_str)
            .is_some_and(lifecycle)
        || object
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(lifecycle)
        || object
            .get("event_type")
            .and_then(Value::as_str)
            .is_some_and(lifecycle)
        || object
            .get("lifecycle")
            .and_then(Value::as_str)
            .is_some_and(lifecycle)
}
