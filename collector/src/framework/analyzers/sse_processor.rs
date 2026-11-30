// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 eunomia-bpf org.

use super::{Analyzer, AnalyzerError};
use crate::framework::core::Event;
use crate::framework::runners::EventStream;
use async_trait::async_trait;
use futures::stream::StreamExt;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::{Arc, Mutex};

use super::call_observation::GeminiCandidates;
use super::event::SSEProcessorEvent;

/// Source of frame-level loss diagnostics. It is deliberately distinct from
/// `sse_processor`: a diagnostic is not a response and must never be routed as
/// one.
const SSE_DIAGNOSTIC_SOURCE: &str = "sse_processor_diagnostic";
const MAX_PARTIAL_FRAME_STREAMS: usize = 64;
const MAX_TOTAL_PARTIAL_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_PARTIAL_FRAME_BYTES: usize = 2 * 1024 * 1024;
const MAX_LLM_ACCUMULATORS: usize = 64;
const MAX_LLM_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOTAL_LLM_BYTES: usize = 4 * 1024 * 1024;

/// SSE Event Processor that merges Server-Sent Events content fragments
pub struct SSEProcessor {
    /// Store accumulated SSE content by connection + message ID
    pub(crate) sse_buffers: Arc<Mutex<HashMap<String, SSEAccumulator>>>,
    /// Timeout for incomplete SSE streams (in milliseconds)
    timeout_ms: u64,
    /// Enable debug output (matches Python quiet flag)
    debug: bool,
}

/// Capture identity of the LLM stream an accumulator belongs to.
#[derive(Clone, Debug)]
pub(crate) struct LlmStreamIdentity {
    pid: u32,
    tid: u64,
    ssl_ptr: Option<u64>,
    direction: String,
    comm: String,
}

impl LlmStreamIdentity {
    fn from_event(event: &Event) -> Self {
        Self {
            pid: event
                .data
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok())
                .unwrap_or(event.pid),
            tid: event.data.get("tid").and_then(Value::as_u64).unwrap_or(0),
            ssl_ptr: event
                .data
                .get("ssl_ptr")
                .and_then(Value::as_u64)
                .filter(|ssl_ptr| *ssl_ptr != 0),
            direction: SSEProcessor::frame_direction(event),
            comm: event.comm.clone(),
        }
    }
}

/// Accumulator for SSE events belonging to the same message
pub(crate) struct SSEAccumulator {
    pub(crate) message_id: Option<String>,
    pub(crate) accumulated_text: String,
    /// Reasoning bytes witnessed in thinking/reasoning deltas. Never merged
    /// into `accumulated_text`; reasoning is not assistant content.
    pub(crate) reasoning_chars: usize,
    /// Per-block-index accumulated JSON (fix: was single String concatenating all blocks)
    pub(crate) accumulated_json: HashMap<usize, String>,
    /// Current content block index (from content_block_start)
    pub(crate) current_block_index: Option<usize>,
    pub(crate) events: Vec<SSEEvent>,
    pub(crate) is_complete: bool,
    pub(crate) last_update: u64,
    pub(crate) has_message_start: bool,
    pub(crate) start_time: u64,
    pub(crate) end_time: u64,
    /// Capture time of the first *content* token (`None` until one is seen).
    /// Thinking deltas, tool-JSON deltas and metadata frames never set it.
    pub(crate) first_content_time: Option<u64>,
    /// Retained frame bytes plus per-event storage overhead; drives the caps.
    pub(crate) payload_bytes: usize,
    /// Capture identity for diagnostic-only eviction reports.
    pub(crate) identity: Option<LlmStreamIdentity>,
}

impl SSEAccumulator {
    fn new(timestamp: u64) -> Self {
        Self {
            message_id: None,
            accumulated_text: String::new(),
            reasoning_chars: 0,
            accumulated_json: HashMap::new(),
            current_block_index: None,
            events: Vec::new(),
            is_complete: false,
            last_update: timestamp,
            has_message_start: false,
            start_time: timestamp,
            end_time: timestamp,
            first_content_time: None,
            payload_bytes: 0,
            identity: None,
        }
    }
}

/// Parsed SSE event - matches ssl_log_analyzer.py structure
#[derive(Clone, Debug)]
pub(crate) struct SSEEvent {
    pub(crate) event: Option<String>,
    pub(crate) data: Option<String>,
    pub(crate) id: Option<String>,
    pub(crate) parsed_data: Option<Value>,
    pub(crate) raw_data: Option<String>,
}

/// One half of a frame-stream identity. A captured TLS session is addressed by
/// its process-local `ssl_ptr`; when the producer did not supply one, the
/// thread is the only available discriminator.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum FrameOwner {
    SslPtr(u64),
    Thread(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FrameKey {
    pid: u64,
    owner: FrameOwner,
    direction: String,
}

/// Incremental frame text for one captured TLS stream.
struct FrameStream {
    buffer: String,
    first_timestamp: u64,
    last_update: u64,
    pid: u32,
    tid: u64,
    comm: String,
}

impl FrameStream {
    fn new(event: &Event) -> Self {
        Self {
            buffer: String::new(),
            first_timestamp: event.timestamp,
            last_update: event.timestamp,
            pid: event.pid,
            tid: event.data.get("tid").and_then(Value::as_u64).unwrap_or(0),
            comm: event.comm.clone(),
        }
    }
}

fn frame_diagnostic(
    key: &FrameKey,
    stream: &FrameStream,
    reason: &str,
    dropped_bytes: usize,
    timestamp: u64,
) -> Event {
    let (ssl_ptr, tid) = match key.owner {
        FrameOwner::SslPtr(ssl_ptr) => (Value::from(ssl_ptr), Value::from(stream.tid)),
        FrameOwner::Thread(tid) => (Value::Null, Value::from(tid)),
    };

    Event::new_with_timestamp(
        timestamp,
        SSE_DIAGNOSTIC_SOURCE.to_string(),
        stream.pid,
        stream.comm.clone(),
        json!({
            "diagnostic": "incomplete_sse_frame",
            "incomplete_reason": reason,
            "pid": key.pid,
            "tid": tid,
            "ssl_ptr": ssl_ptr,
            "direction": key.direction,
            "buffered_bytes": stream.buffer.len(),
            "discarded_bytes": dropped_bytes,
            "captured_timestamp_ns": stream.first_timestamp,
            "last_update_ns": stream.last_update,
        }),
    )
}

/// Report a discarded LLM accumulator without copying any response payload.
///
/// The analyzer's output is a diagnostic, not a response: it carries only
/// capture identity, reason, and byte/event counters.
fn llm_accumulator_diagnostic(accumulator: &SSEAccumulator, reason: &str, timestamp: u64) -> Event {
    let (pid, tid, ssl_ptr, direction, comm) = accumulator
        .identity
        .as_ref()
        .map(|identity| {
            (
                identity.pid,
                identity.tid,
                identity.ssl_ptr,
                identity.direction.clone(),
                identity.comm.clone(),
            )
        })
        .unwrap_or((0, 0, None, String::new(), String::new()));

    Event::new_with_timestamp(
        timestamp,
        SSE_DIAGNOSTIC_SOURCE.to_string(),
        pid,
        comm,
        json!({
            "diagnostic": "incomplete_llm_accumulator",
            "incomplete_reason": reason,
            "pid": pid,
            "tid": tid,
            "ssl_ptr": ssl_ptr,
            "direction": direction,
            "message_id": accumulator.message_id.as_deref(),
            "buffered_bytes": accumulator.payload_bytes,
            "event_count": accumulator.events.len(),
            "captured_timestamp_ns": accumulator.start_time,
            "last_update_ns": accumulator.last_update,
        }),
    )
}

fn oldest_llm_accumulator(buffers: &HashMap<String, SSEAccumulator>) -> Option<String> {
    buffers
        .iter()
        // Ties break on key: the victim decides which LLM response loses its
        // partial state, so it must not depend on HashMap iteration order
        // (seed-randomised per process) — the same capture has to analyse the
        // same way on every run and every machine.
        .min_by_key(|(key, accumulator)| (accumulator.last_update, key.as_str()))
        .map(|(key, _)| key.clone())
}

struct SseProcessState {
    inner: EventStream,
    buffers: Arc<Mutex<HashMap<String, SSEAccumulator>>>,
    frames: HashMap<FrameKey, FrameStream>,
    pending: VecDeque<Event>,
    finished: bool,
    debug: bool,
    timeout_ns: u64,
}

impl SseProcessState {
    fn expire(&mut self, now: u64) {
        // Evict stale LLM accumulators on every SSL event (not just SSE).
        //
        // Eviction discards whatever was accumulated, so it must be visible.
        // Silently dropping it is indistinguishable from "this stream produced
        // nothing", which is exactly how an unterminated stream stayed
        // invisible: before OpenAI's `[DONE]` sentinel was recognised, every
        // OpenAI response was evicted here and nothing said so.
        let evicted: Vec<SSEAccumulator> = {
            let mut buffers_lock = self.buffers.lock().unwrap();
            let stale: Vec<String> = buffers_lock
                .iter()
                .filter(|(_, accumulator)| {
                    now.saturating_sub(accumulator.last_update) >= self.timeout_ns
                })
                .map(|(key, _)| key.clone())
                .collect();
            stale
                .into_iter()
                .filter_map(|key| buffers_lock.remove(&key))
                .collect()
        };
        if !evicted.is_empty() {
            eprintln!(
                "sse_processor: evicted {} incomplete LLM accumulator(s) idle for more than {} ms",
                evicted.len(),
                self.timeout_ns / 1_000_000
            );
        }
        for accumulator in evicted {
            self.pending.push_back(llm_accumulator_diagnostic(
                &accumulator,
                "idle_timeout",
                now,
            ));
        }

        let stale: Vec<FrameKey> = self
            .frames
            .iter()
            .filter(|(_, stream)| now.saturating_sub(stream.last_update) >= self.timeout_ns)
            .map(|(key, _)| key.clone())
            .collect();
        for key in stale {
            self.drop_stream(&key, "idle_timeout", now);
        }
    }

    fn handle_event(&mut self, event: Event) {
        if event.source != "ssl" && event.source != "http_parser" {
            self.pending.push_back(event);
            return;
        }

        // Raw fragments buffered by PayloadNormalizer will be replaced by one
        // decoded event when the message completes. Parsing them here as well
        // would emit the same content twice (and an empty response for the
        // header-only fragment).
        if event.data.get("partial").and_then(Value::as_bool) == Some(true) {
            self.pending.push_back(event);
            return;
        }

        self.expire(event.timestamp);

        // `ssl` carries `data`; a plaintext `http_parser` response carries the
        // body decoded by HTTPParser. Only response bodies with an SSE content
        // type belong to this processor.
        let data = if event.source == "ssl" {
            event.data.get("data").and_then(Value::as_str)
        } else {
            if event.data.get("message_type").and_then(Value::as_str) != Some("response") {
                self.pending.push_back(event);
                return;
            }
            let is_sse = event
                .data
                .get("headers")
                .and_then(Value::as_object)
                .and_then(|headers| headers.get("content-type"))
                .and_then(Value::as_str)
                .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"));
            if !is_sse {
                self.pending.push_back(event);
                return;
            }
            event.data.get("body").and_then(Value::as_str)
        };
        let Some(data) = data else {
            self.pending.push_back(event);
            return;
        };

        let key = SSEProcessor::frame_key(&event);
        let active = self.frames.contains_key(&key);
        if !active && !SSEProcessor::is_sse_data(data) && !SSEProcessor::looks_like_sse_start(data)
        {
            self.pending.push_back(event);
            return;
        }

        self.feed(key, data, &event);
    }

    fn feed(&mut self, key: FrameKey, data: &str, event: &Event) {
        let timestamp = event.timestamp;
        match self.frames.get_mut(&key) {
            Some(stream) => {
                if stream.buffer.is_empty() {
                    stream.first_timestamp = timestamp;
                }
                stream.last_update = timestamp;
                stream.buffer.push_str(data);
            }
            None => {
                let mut stream = FrameStream::new(event);
                stream.buffer.push_str(data);
                self.frames.insert(key.clone(), stream);
            }
        }

        let mut complete = Vec::new();
        let mut diagnostics = Vec::new();
        let mut empty = false;
        {
            let stream = self.frames.get_mut(&key).expect("frame stream inserted");
            while let Some((frame_end, next)) = SSEProcessor::find_frame_boundary(&stream.buffer) {
                if frame_end > MAX_PARTIAL_FRAME_BYTES {
                    stream.buffer.drain(..next);
                    diagnostics.push(frame_diagnostic(
                        &key,
                        stream,
                        "frame_limit",
                        frame_end,
                        timestamp,
                    ));
                    if stream.buffer.is_empty() {
                        empty = true;
                    } else {
                        stream.first_timestamp = timestamp;
                    }
                    continue;
                }

                let frame = stream.buffer[..frame_end].to_string();
                let frame_start = stream.first_timestamp;
                stream.buffer.drain(..next);
                complete.push((frame, frame_start));
                if stream.buffer.is_empty() {
                    empty = true;
                } else {
                    stream.first_timestamp = timestamp;
                }
            }

            if !empty && stream.buffer.len() > MAX_PARTIAL_FRAME_BYTES {
                let dropped = stream.buffer.len();
                stream.buffer.clear();
                diagnostics.push(frame_diagnostic(
                    &key,
                    stream,
                    "frame_limit",
                    dropped,
                    timestamp,
                ));
                empty = true;
            }
        }

        if empty {
            self.frames.remove(&key);
        }
        for diagnostic in diagnostics {
            eprintln!(
                "sse_processor: discarded {} byte(s) of incomplete SSE frame text ({}); \
                 remaining buffered bytes: {}",
                diagnostic.data["discarded_bytes"].as_u64().unwrap_or(0),
                diagnostic.data["incomplete_reason"]
                    .as_str()
                    .unwrap_or("unknown"),
                diagnostic.data["buffered_bytes"].as_u64().unwrap_or(0),
            );
            self.pending.push_back(diagnostic);
        }
        for (frame, frame_start) in complete {
            self.handle_complete_frame(event, &frame, frame_start);
        }

        self.enforce_frame_caps(timestamp);
    }

    fn handle_complete_frame(&mut self, event: &Event, frame: &str, frame_start: u64) {
        let sse_events = SSEProcessor::parse_sse_events_from_chunk(frame);
        if sse_events.is_empty() {
            return;
        }

        // MCP has independently framed JSON-RPC messages and no LLM
        // terminator. Deliver each complete frame without holding an
        // indefinitely open subscription in the LLM accumulator.
        if SSEProcessor::is_mcp_frame(&sse_events) {
            let merged =
                SSEProcessor::deliver_mcp_frame(event, &sse_events, frame_start, self.debug);
            self.pending.push_back(merged);
            return;
        }

        let mut diagnostics = Vec::new();
        if let Some(merged) = SSEProcessor::accumulate_llm_frame(
            event,
            &sse_events,
            frame_start,
            &self.buffers,
            self.debug,
            &mut diagnostics,
        ) {
            self.pending.push_back(merged);
        }
        for diagnostic in diagnostics {
            self.pending.push_back(diagnostic);
        }
    }

    fn drop_stream(&mut self, key: &FrameKey, reason: &str, timestamp: u64) {
        let Some(stream) = self.frames.remove(key) else {
            return;
        };
        if stream.buffer.is_empty() {
            return;
        }

        eprintln!(
            "sse_processor: discarding {} byte(s) from incomplete SSE frame stream \
             (pid={}, ssl_ptr={:?}, direction={}, reason={reason})",
            stream.buffer.len(),
            key.pid,
            key.owner,
            key.direction,
        );
        let diagnostic = frame_diagnostic(key, &stream, reason, stream.buffer.len(), timestamp);
        self.pending.push_back(diagnostic);
    }

    fn oldest_stream(&self) -> Option<FrameKey> {
        self.frames
            .iter()
            .min_by_key(|(_, stream)| stream.last_update)
            .map(|(key, _)| key.clone())
    }

    fn enforce_frame_caps(&mut self, timestamp: u64) {
        while self.frames.len() > MAX_PARTIAL_FRAME_STREAMS {
            let Some(key) = self.oldest_stream() else {
                break;
            };
            self.drop_stream(&key, "stream_limit", timestamp);
        }

        loop {
            let total: usize = self.frames.values().map(|s| s.buffer.len()).sum();
            if total <= MAX_TOTAL_PARTIAL_FRAME_BYTES {
                break;
            }
            let Some(key) = self.oldest_stream() else {
                break;
            };
            self.drop_stream(&key, "byte_limit", timestamp);
        }
    }

    fn finish(&mut self) {
        self.finished = true;
        let pending: Vec<(FrameKey, u64)> = self
            .frames
            .iter()
            .map(|(key, stream)| (key.clone(), stream.last_update))
            .collect();
        for (key, timestamp) in pending {
            self.drop_stream(&key, "end_of_input", timestamp);
        }

        let evicted: Vec<SSEAccumulator> = {
            let mut buffers_lock = self.buffers.lock().unwrap();
            buffers_lock
                .drain()
                .map(|(_, accumulator)| accumulator)
                .collect()
        };
        for accumulator in evicted {
            let timestamp = accumulator.last_update;
            self.pending.push_back(llm_accumulator_diagnostic(
                &accumulator,
                "end_of_input",
                timestamp,
            ));
        }
    }
}

impl SSEProcessor {
    /// Create a new SSEProcessor with default timeout (30 seconds)
    #[allow(dead_code)]
    pub fn new() -> Self {
        Self::new_with_timeout(30_000)
    }

    /// Create a new SSEProcessor with custom timeout
    pub fn new_with_timeout(timeout_ms: u64) -> Self {
        SSEProcessor {
            sse_buffers: Arc::new(Mutex::new(HashMap::new())),
            timeout_ms,
            debug: false,
        }
    }

    /// Debug print function - only prints if debug is enabled (matches Python debug_print)
    fn debug_print(&self, message: &str) {
        if self.debug {
            eprintln!("{}", message);
            std::io::stdout().flush().unwrap();
        }
    }

    /// Check if SSL data contains SSE events - enhanced detection
    pub fn is_sse_data(data: &str) -> bool {
        // Look for SSE patterns in the data
        let has_sse_patterns = data.contains("event:") && data.contains("data:");

        // Also check for Content-Type: text/event-stream
        let has_sse_content_type = data.contains("text/event-stream");

        // Check for chunked encoding with SSE events
        let has_chunked_sse = data.contains("Transfer-Encoding: chunked")
            && (data.contains("event:") || data.contains("data:"));

        // Check for standalone data: field (SSE can have just data: without event:)
        let has_sse_data_only =
            data.contains("data:") && (data.contains("\r\n\r\n") || data.contains("\n\n"));

        has_sse_patterns || has_sse_content_type || has_chunked_sse || has_sse_data_only
    }

    /// Whether a chunk can be the beginning of an SSE field line.
    ///
    /// `is_sse_data` needs enough syntax to prove SSE. A TLS boundary can split
    /// the very first `event:`/`data:` token (for example `"e"` then
    /// `"vent: ..."`), so a prefix of one of those lines must enter the
    /// incremental decoder as well.
    fn looks_like_sse_start(data: &str) -> bool {
        if data.is_empty() {
            return false;
        }
        const LINE_PREFIXES: [&str; 5] = ["event:", "data:", "id:", "retry:", ":"];
        LINE_PREFIXES
            .iter()
            .any(|prefix| data.starts_with(prefix) || prefix.starts_with(data))
    }

    fn frame_key(event: &Event) -> FrameKey {
        let pid = event
            .data
            .get("pid")
            .and_then(Value::as_u64)
            .unwrap_or(event.pid as u64);
        let owner = event
            .data
            .get("ssl_ptr")
            .and_then(Value::as_u64)
            .filter(|ssl_ptr| *ssl_ptr != 0)
            .map(FrameOwner::SslPtr)
            .unwrap_or_else(|| {
                FrameOwner::Thread(event.data.get("tid").and_then(Value::as_u64).unwrap_or(0))
            });
        FrameKey {
            pid,
            owner,
            direction: Self::frame_direction(event),
        }
    }

    fn frame_direction(event: &Event) -> String {
        let raw = event
            .data
            .get("direction")
            .and_then(Value::as_str)
            .or_else(|| event.data.get("function").and_then(Value::as_str))
            .unwrap_or("read");
        let lower = raw.to_ascii_lowercase();
        if lower.contains("read") || lower.contains("recv") {
            "read".to_string()
        } else if lower.contains("write") || lower.contains("send") {
            "write".to_string()
        } else {
            raw.to_string()
        }
    }

    /// Scope an LLM accumulator to the TLS session and direction that carried
    /// it. When the producer supplies no `ssl_ptr`, keep the legacy pid/tid
    /// fallback unchanged.
    fn llm_scope(event: &Event) -> String {
        let pid = event
            .data
            .get("pid")
            .and_then(Value::as_u64)
            .unwrap_or(event.pid as u64);
        match event
            .data
            .get("ssl_ptr")
            .and_then(Value::as_u64)
            .filter(|ssl_ptr| *ssl_ptr != 0)
        {
            Some(ssl_ptr) => format!("{}:ssl:{}:{}", pid, ssl_ptr, Self::frame_direction(event)),
            None => {
                let tid = event.data.get("tid").and_then(Value::as_u64).unwrap_or(0);
                format!("{}:{}", pid, tid)
            }
        }
    }

    /// Return `(frame_end, boundary_end)` for the first empty SSE line.
    ///
    /// Both LF and CRLF line endings are consumed. `frame_end` excludes the
    /// blank line so the existing field parser sees exactly one complete frame.
    fn find_frame_boundary(buffer: &str) -> Option<(usize, usize)> {
        let bytes = buffer.as_bytes();
        let mut line_start = 0;
        while line_start < bytes.len() {
            let Some(offset) = bytes[line_start..].iter().position(|byte| *byte == b'\n') else {
                break;
            };
            let newline = line_start + offset;
            let content_end = if newline > line_start && bytes[newline - 1] == b'\r' {
                newline - 1
            } else {
                newline
            };
            if content_end == line_start {
                return Some((line_start, newline + 1));
            }
            line_start = newline + 1;
        }
        None
    }

    fn is_mcp_frame(events: &[SSEEvent]) -> bool {
        !events.is_empty()
            && events
                .iter()
                .all(|event| event.parsed_data.as_ref().is_some_and(Self::is_json_rpc))
    }

    /// A single JSON-RPC message or a JSON-RPC batch (an array with at least
    /// one member). The batch shape matters: MCP parsing supports batches, so
    /// treating one as an LLM frame stranded its calls in an accumulator that
    /// no LLM terminator ever completes.
    fn is_json_rpc(value: &Value) -> bool {
        if value.get("jsonrpc").and_then(Value::as_str) == Some("2.0") {
            return true;
        }
        value.as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| item.get("jsonrpc").and_then(Value::as_str) == Some("2.0"))
        })
    }

    fn deliver_mcp_frame(
        event: &Event,
        sse_events: &[SSEEvent],
        frame_start: u64,
        debug: bool,
    ) -> Event {
        let mut accumulator = SSEAccumulator::new(frame_start);
        accumulator.last_update = event.timestamp;
        accumulator.end_time = event.timestamp;
        Self::accumulate_content(&mut accumulator, sse_events, frame_start, debug);
        Self::create_merged_event(
            Self::generate_connection_id(event, sse_events),
            &accumulator,
            event,
        )
    }

    fn accumulate_llm_frame(
        event: &Event,
        sse_events: &[SSEEvent],
        frame_start: u64,
        buffers: &Arc<Mutex<HashMap<String, SSEAccumulator>>>,
        debug: bool,
        diagnostics: &mut Vec<Event>,
    ) -> Option<Event> {
        // Check if this frame contains only metadata events (no content potential)
        let has_content_potential = sse_events.iter().any(|sse_event| {
            if let Some(event_type) = &sse_event.event {
                match event_type.as_str() {
                    // These events can contain or lead to content
                    "message_start" | "content_block_start" | "content_block_delta" => true,
                    // These are completion/control events but still important
                    "message_stop" | "content_block_stop" => true,
                    // These are pure metadata
                    "message_delta" | "ping" => false,
                    // Unknown events might have content
                    _ => true,
                }
            } else {
                // Events without type might have content
                true
            }
        });

        // Be more conservative about skipping frames - only skip pure ping/metadata
        // Always process message_stop events even if they seem like "metadata"
        let should_skip_frame = !has_content_potential
            && sse_events.iter().all(|event| {
                if let Some(event_type) = &event.event {
                    matches!(event_type.as_str(), "ping" | "message_delta")
                } else {
                    false
                }
            });

        if should_skip_frame {
            let connection_id = Self::generate_connection_id(event, sse_events);
            let conn_prefix = format!("{}:", Self::llm_scope(event));
            let buffers_lock = buffers.lock().unwrap();
            let has_existing_accumulator = buffers_lock.contains_key(&connection_id)
                || buffers_lock.keys().any(|id| id.starts_with(&conn_prefix));
            drop(buffers_lock);

            if !has_existing_accumulator {
                if debug {
                    eprintln!(
                        "[DEBUG] Skipping metadata-only frame with no existing accumulator: {:?}",
                        sse_events
                            .iter()
                            .map(|event| event.event.as_deref().unwrap_or("none"))
                            .collect::<Vec<_>>()
                    );
                }
                return None;
            }
        }

        if debug {
            eprintln!(
                "[DEBUG] Processing SSE frame at timestamp {} - found {} events",
                event.timestamp,
                sse_events.len()
            );
            for (index, sse_event) in sse_events.iter().enumerate() {
                let event_type = sse_event.event.as_deref().unwrap_or("none");
                eprintln!("[DEBUG]   Event {}: type={}", index + 1, event_type);
            }
            std::io::stdout().flush().unwrap();
        }

        let connection_id = Self::generate_connection_id(event, sse_events);
        let mut buffers_lock = buffers.lock().unwrap();
        let mut final_connection_id = connection_id.clone();

        let scope = Self::llm_scope(event);

        // If we have a message_start event, use its message ID as the definitive connection ID
        if let Some(message_id) = Self::extract_message_id(sse_events) {
            final_connection_id = format!("{}:{}", scope, message_id);
        } else {
            // For events without message_start, try to find an existing
            // accumulator that belongs to the same capture scope.
            let conn_prefix = format!("{}:", scope);

            for (existing_id, accumulator) in buffers_lock.iter() {
                if existing_id.starts_with(&conn_prefix) && !accumulator.is_complete {
                    let has_message_stop = accumulator
                        .events
                        .iter()
                        .any(|event| event.event.as_deref() == Some("message_stop"));
                    if !has_message_stop {
                        final_connection_id = existing_id.clone();
                        break;
                    }
                }
            }
        }

        let accumulator = buffers_lock
            .entry(final_connection_id.clone())
            .or_insert_with(|| {
                let mut accumulator = SSEAccumulator::new(frame_start);
                accumulator.identity = Some(LlmStreamIdentity::from_event(event));
                accumulator
            });
        accumulator.last_update = event.timestamp;
        accumulator.end_time = event.timestamp;
        accumulator.start_time = accumulator.start_time.min(frame_start);

        Self::accumulate_content(accumulator, sse_events, frame_start, debug);

        let over_message_cap = accumulator.payload_bytes > MAX_LLM_MESSAGE_BYTES;
        let complete = !over_message_cap && Self::is_sse_complete(accumulator);

        let result_event = if complete {
            if debug {
                let json_total: usize =
                    accumulator.accumulated_json.values().map(|s| s.len()).sum();
                eprintln!("[DEBUG] Finalizing SSE response:");
                eprintln!("  - Text parts: {:?}", accumulator.accumulated_text);
                eprintln!("  - JSON blocks: {:?}", accumulator.accumulated_json);
                eprintln!("  - Merged text: '{}'", accumulator.accumulated_text);
                eprintln!("  - Merged JSON blocks: {:?}", accumulator.accumulated_json);
                eprintln!("  - Event count: {}", accumulator.events.len());
                eprintln!(
                    "[DEBUG] SSEProcessor: Completed SSE stream for connection {} - {} text chars, {} json chars, {} events",
                    final_connection_id,
                    accumulator.accumulated_text.len(),
                    json_total,
                    accumulator.events.len()
                );
                std::io::stdout().flush().unwrap();
            }

            if Self::has_meaningful_content(accumulator) {
                Some(Self::create_merged_event(
                    final_connection_id.clone(),
                    accumulator,
                    event,
                ))
            } else {
                if debug {
                    eprintln!(
                        "[DEBUG] SSE stream {} contains no meaningful content - skipping event creation",
                        final_connection_id
                    );
                }
                None
            }
        } else {
            None
        };

        if over_message_cap {
            if let Some(evicted) = buffers_lock.remove(&final_connection_id) {
                diagnostics.push(llm_accumulator_diagnostic(
                    &evicted,
                    "message_byte_limit",
                    event.timestamp,
                ));
            }
        } else if complete {
            buffers_lock.remove(&final_connection_id);
        }

        diagnostics.extend(Self::enforce_llm_caps(&mut buffers_lock, event.timestamp));
        drop(buffers_lock);
        result_event
    }

    /// Evict oldest incomplete LLM accumulators until both the active-count
    /// and total-payload bounds hold. Each eviction is returned as a separate
    /// payload-free diagnostic.
    fn enforce_llm_caps(
        buffers: &mut HashMap<String, SSEAccumulator>,
        timestamp: u64,
    ) -> Vec<Event> {
        let mut diagnostics = Vec::new();

        while buffers.len() > MAX_LLM_ACCUMULATORS {
            let Some(key) = oldest_llm_accumulator(buffers) else {
                break;
            };
            let Some(evicted) = buffers.remove(&key) else {
                break;
            };
            diagnostics.push(llm_accumulator_diagnostic(
                &evicted,
                "stream_limit",
                timestamp,
            ));
        }

        loop {
            let total: usize = buffers.values().map(|acc| acc.payload_bytes).sum();
            if total <= MAX_TOTAL_LLM_BYTES {
                break;
            }
            let Some(key) = oldest_llm_accumulator(buffers) else {
                break;
            };
            let Some(evicted) = buffers.remove(&key) else {
                break;
            };
            diagnostics.push(llm_accumulator_diagnostic(
                &evicted,
                "byte_limit",
                timestamp,
            ));
        }

        diagnostics
    }

    /// Parse SSE events from a single chunk - matches ssl_log_analyzer.py parse_sse_events_from_chunk
    pub(crate) fn parse_sse_events_from_chunk(chunk_content: &str) -> Vec<SSEEvent> {
        let mut events = Vec::new();

        // Split by double newlines to separate events - matches Python: re.split(r'\n\s*\n', chunk_content)
        let event_blocks: Vec<&str> = chunk_content.split("\n\n").collect();

        for block in event_blocks {
            if block.trim().is_empty() {
                continue;
            }

            let mut event = SSEEvent {
                event: None,
                data: None,
                id: None,
                parsed_data: None,
                raw_data: None,
            };
            let mut data_lines = Vec::new();

            for line in block.split('\n') {
                let line = line.trim();
                if line.starts_with("event:") {
                    event.event = Some(line[6..].trim().to_string());
                } else if line.starts_with("data:") {
                    data_lines.push(line[5..].trim());
                } else if line.starts_with("id:") {
                    event.id = Some(line[3..].trim().to_string());
                }
            }

            if !data_lines.is_empty() {
                let combined_data = data_lines.join("\n");
                event.data = Some(combined_data.clone());

                // Try to parse as JSON
                match serde_json::from_str::<Value>(&combined_data) {
                    Ok(parsed_json) => {
                        event.parsed_data = Some(parsed_json);
                    }
                    Err(_) => {
                        event.raw_data = Some(combined_data);
                    }
                }
            }

            if event.event.is_some() || event.data.is_some() {
                events.push(event);
            }
        }

        events
    }

    /// Parse SSE events from raw SSL data.
    ///
    /// The runtime pipeline feeds the incremental decoder instead; this
    /// one-shot helper remains for the static parser tests.
    #[cfg(test)]
    pub(crate) fn parse_sse_events(data: &str) -> Vec<SSEEvent> {
        // Clean up chunked encoding first
        let clean_data = Self::clean_chunked_content(data);

        // Use the chunk parser
        Self::parse_sse_events_from_chunk(&clean_data)
    }

    /// Clean HTTP chunked encoding artifacts from content - matches ssl_log_analyzer.py logic
    pub fn clean_chunked_content(content: &str) -> String {
        let mut content_parts = Vec::new();
        let lines: Vec<&str> = content.split("\r\n").collect();

        // If no \r\n delimiter found, there is no HTTP chunked encoding to clean.
        // Return content as-is to preserve SSE data that uses only \n delimiters.
        if lines.len() <= 1 {
            return content.to_string();
        }

        let mut i = 0;
        while i < lines.len() {
            let line = lines[i].trim();

            // Check if this is a chunk size (hex number) - matches Python regex r'^[0-9a-fA-F]+$'
            if !line.is_empty() && line.chars().all(|c| c.is_ascii_hexdigit()) {
                let chunk_size = u32::from_str_radix(line, 16).unwrap_or(0);
                if chunk_size == 0 {
                    break;
                }

                // Get the chunk content (next line)
                i += 1;
                if i < lines.len() {
                    content_parts.push(lines[i]);
                }
            }
            i += 1;
        }

        // If no hex chunk sizes were found, return original content as-is
        if content_parts.is_empty() {
            return content.to_string();
        }

        // Join all content and return - matches Python: '\n'.join(content_parts)
        content_parts.join("\n")
    }

    /// Generate a connection ID scoped to the captured stream and message.
    fn generate_connection_id(event: &Event, sse_events: &[SSEEvent]) -> String {
        let scope = Self::llm_scope(event);

        // First, try to extract message ID from the SSE events
        if let Some(message_id) = Self::extract_message_id(sse_events) {
            return format!("{}:{}", scope, message_id);
        }

        // If no message ID, use a persistent connection identifier
        // Use a much larger time window (10 minutes) to keep long SSE streams together
        // This ensures that streaming responses don't get fragmented
        let timestamp = event.timestamp;
        let window = timestamp / 600_000_000_000; // Convert to 10-minute windows
        format!("{}:{}", scope, window)
    }

    /// Extract the message ID from SSE events.
    ///
    /// Anthropic puts it in `message_start.message.id`. OpenAI Chat
    /// Completions carries it as a top-level `id` on every chunk and has no
    /// `message_start` at all, so without the second pass an OpenAI stream
    /// would fall back to the coarse `{pid}:{tid}:{10-minute window}` key —
    /// two responses multiplexed onto one tid would then share a single
    /// accumulator and be merged into one another.
    fn extract_message_id(events: &[SSEEvent]) -> Option<String> {
        for event in events {
            if let Some(event_type) = &event.event
                && event_type == "message_start"
                && let Some(parsed_data) = &event.parsed_data
                && let Some(message) = parsed_data.get("message")
                && let Some(id) = message.get("id")
                && let Some(id_str) = id.as_str()
            {
                return Some(id_str.to_string());
            }
        }

        // OpenAI Responses carries its stable response id under `response.id`
        // in `response.created` / `response.completed`. Using it as the
        // accumulator key keeps two responses on one tid apart.
        for event in events {
            if let Some(id_str) = event
                .parsed_data
                .as_ref()
                .and_then(|parsed| parsed.get("response"))
                .and_then(|response| response.get("id"))
                .and_then(|id| id.as_str())
                .filter(|id| !id.is_empty())
            {
                return Some(id_str.to_string());
            }
        }

        // Gemini carries `responseId` on every stream chunk.
        for event in events {
            if let Some(id_str) = event
                .parsed_data
                .as_ref()
                .and_then(|parsed| parsed.get("responseId"))
                .and_then(|id| id.as_str())
                .filter(|id| !id.is_empty())
            {
                return Some(id_str.to_string());
            }
        }

        // OpenAI Chat Completions chunk: top-level string `id` alongside
        // `choices`. (There is no `event:` line to match on.)
        for event in events {
            if let Some(parsed_data) = &event.parsed_data
                && parsed_data.get("choices").is_some()
                && let Some(id_str) = parsed_data.get("id").and_then(|v| v.as_str())
            {
                return Some(id_str.to_string());
            }
        }

        None
    }

    /// Check whether the SSE stream has reached its provider's terminator.
    ///
    /// The terminator is provider-specific, and looking for only one of them
    /// silently disabled finalization for every other provider:
    ///
    /// | Protocol | Terminator |
    /// |---|---|
    /// | Anthropic Messages | `event: message_stop` (or `error`) |
    /// | OpenAI Chat Completions | a bare `data: [DONE]` sentinel — there is no `event:` line at all |
    /// | OpenAI Responses | `response.completed`, `response.failed`, or `response.incomplete` |
    /// | Gemini | every observed candidate's `finishReason` |
    /// | any provider | a payload with a non-null `error` object |
    ///
    /// For Anthropic the sequence is message_start → content_block_* →
    /// message_delta → message_stop, and only `message_stop` is reliable:
    /// every other event can repeat or be absent. Do not finalize on size
    /// alone — size-based early finalization splits `input_json_delta`
    /// fragments across batches and loses `content_block_start`, producing
    /// unknown_tool / malformed intents downstream.
    ///
    /// Gemini has no Anthropic/OpenAI sentinel: a candidate's `finishReason`
    /// is the only completion signal. Candidates are independent alternatives
    /// that finish at different times, so the response is complete only once
    /// every observed candidate has reported a concrete reason; the first
    /// candidate to finish must not discard the others. The `responseId` key
    /// still prevents a later request on the same connection from being merged
    /// into this one.
    fn is_sse_complete(accumulator: &SSEAccumulator) -> bool {
        let mut gemini = GeminiCandidates::default();
        for event in &accumulator.events {
            if let Some(event_type) = &event.event {
                match event_type.as_str() {
                    // `message_stop` and `error` are Anthropic's; the Responses
                    // API names its terminal events explicitly.
                    "message_stop"
                    | "error"
                    | "response.completed"
                    | "response.failed"
                    | "response.incomplete" => return true,
                    _ => {}
                }
            }

            // OpenAI Chat Completions terminates with a sentinel that is not
            // JSON and carries no event name.
            if let Some(data) = &event.data
                && data.trim() == "[DONE]"
            {
                return true;
            }

            // Responses and Gemini put the terminator inside the payload.
            if let Some(parsed) = &event.parsed_data {
                if let Some("response.completed" | "response.failed" | "response.incomplete") =
                    parsed.get("type").and_then(|v| v.as_str())
                {
                    return true;
                }
                // A provider error payload is terminal for every protocol. It
                // has no `[DONE]`/`message_stop` companion, so without this the
                // errored call waited for the idle timeout and was never
                // observed.
                if parsed.get("error").is_some_and(|error| !error.is_null()) {
                    return true;
                }
                gemini.observe_chunk(parsed);
            }
        }

        gemini.all_finished()
    }

    /// Check if SSE stream contains meaningful content worth creating an event for
    fn has_meaningful_content(accumulator: &SSEAccumulator) -> bool {
        // Content is meaningful if:
        // 1. We have accumulated text content
        // 2. We have accumulated JSON content
        // 3. We have content_block_delta events (indicates content stream)
        // 4. We have a substantial number of events (suggests real content stream)

        if !accumulator.accumulated_text.is_empty()
            || !accumulator.accumulated_json.is_empty()
            || accumulator.reasoning_chars > 0
        {
            // Still need to check per-index JSON, is_empty() on HashMap works
            return true;
        }

        // Responses `function_call` items and Gemini `functionCall` parts are
        // structured tool calls with no Anthropic text/JSON delta, so the
        // generic content checks below never see them.
        if Self::has_native_tool_content(accumulator) {
            return true;
        }

        // A response without tool/text deltas can still carry observed
        // usage, an empty completion, or an error. Preserve its wire frames
        // for metadata extraction rather than inventing display content.
        if accumulator.events.iter().any(|event| {
            let Some(parsed) = &event.parsed_data else {
                return false;
            };
            // An error payload is the only evidence of an errored call. Drop
            // it and the failure becomes invisible instead of observed.
            if parsed.get("error").is_some_and(|error| !error.is_null()) {
                return true;
            }
            match parsed.get("type").and_then(Value::as_str) {
                Some("message_start") => parsed.get("message").is_some_and(Value::is_object),
                Some(
                    "response.created"
                    | "response.completed"
                    | "response.failed"
                    | "response.incomplete",
                ) => parsed.get("response").is_some_and(Value::is_object),
                _ => {
                    parsed.get("choices").is_some_and(Value::is_array)
                        || parsed.get("candidates").is_some_and(Value::is_array)
                }
            }
        }) {
            return true;
        }

        // Check if we have content_block_delta events (indicates content stream)
        let mut has_content_deltas = false;
        let mut has_message_start = false;
        let mut metadata_only_count = 0;

        for event in &accumulator.events {
            if let Some(event_type) = &event.event {
                match event_type.as_str() {
                    "content_block_delta" => has_content_deltas = true,
                    "message_start" => has_message_start = true,
                    // These are metadata-only events
                    "message_stop"
                    | "message_delta"
                    | "ping"
                    | "content_block_stop"
                    | "content_block_start" => {
                        metadata_only_count += 1;
                    }
                    _ => {}
                }
            }
        }

        // Stream is meaningful if:
        // - It has content_block_delta events, OR
        // - It has message_start and is not just a few metadata events
        has_content_deltas
            || (has_message_start
                && accumulator.events.len() > 3
                && metadata_only_count < accumulator.events.len())
    }

    /// Whether any accumulated event carries a complete native tool call.
    ///
    /// These providers do not emit Anthropic `content_block_*` deltas, so the
    /// merged event's `json_content` stays empty. The raw events are the only
    /// place the call exists, and routing rebuilds them for the extractor.
    fn has_native_tool_content(accumulator: &SSEAccumulator) -> bool {
        accumulator.events.iter().any(|event| {
            let Some(parsed) = &event.parsed_data else {
                return false;
            };
            Self::responses_event_has_function_call(parsed)
                || Self::gemini_event_has_function_call(parsed)
        })
    }

    /// A completed Responses `function_call` item, either standalone or inside
    /// the terminal response's `output[]`.
    fn responses_event_has_function_call(parsed: &Value) -> bool {
        match parsed.get("type").and_then(|v| v.as_str()) {
            Some("response.output_item.done") => parsed
                .get("item")
                .is_some_and(Self::is_responses_function_call),
            Some("response.completed") => parsed
                .get("response")
                .and_then(|response| response.get("output"))
                .and_then(|output| output.as_array())
                .is_some_and(|output| output.iter().any(Self::is_responses_function_call)),
            _ => false,
        }
    }

    fn is_responses_function_call(item: &Value) -> bool {
        item.get("type").and_then(|v| v.as_str()) == Some("function_call")
            && item
                .get("name")
                .and_then(|v| v.as_str())
                .is_some_and(|name| !name.trim().is_empty())
    }

    /// A complete Gemini `functionCall` part. Gemini streams the entire call
    /// in one chunk, so `args` must already be present; a call without them is
    /// not convertible into a structured intent.
    fn gemini_event_has_function_call(parsed: &Value) -> bool {
        parsed
            .get("candidates")
            .and_then(|v| v.as_array())
            .is_some_and(|candidates| {
                candidates.iter().any(|candidate| {
                    candidate
                        .get("content")
                        .and_then(|content| content.get("parts"))
                        .and_then(|parts| parts.as_array())
                        .is_some_and(|parts| {
                            parts.iter().any(|part| {
                                part.get("functionCall").is_some_and(|call| {
                                    call.get("name")
                                        .and_then(|v| v.as_str())
                                        .is_some_and(|name| !name.trim().is_empty())
                                        && call.get("args").is_some()
                                })
                            })
                        })
                })
            })
    }

    /// Does this wire frame carry the first *content* token?
    ///
    /// Only provider text counts. Anthropic thinking/`input_json` deltas,
    /// metadata frames (`message_start`, `ping`, usage-only chunks) and tool
    /// call frames never satisfy this probe: TTFT must stay unknown instead of
    /// being measured from the wrong token.
    fn event_has_content_token(event: &SSEEvent) -> bool {
        let Some(parsed) = &event.parsed_data else {
            return false;
        };

        // Anthropic: `content_block_delta` text deltas only.
        let event_type = event
            .event
            .as_deref()
            .filter(|name| !name.is_empty())
            .or_else(|| parsed.get("type").and_then(Value::as_str));
        if event_type == Some("content_block_delta") {
            let delta = parsed.get("delta");
            return delta
                .and_then(|delta| delta.get("type"))
                .and_then(Value::as_str)
                == Some("text_delta")
                && delta
                    .and_then(|delta| delta.get("text"))
                    .and_then(Value::as_str)
                    .is_some_and(|text| !text.is_empty());
        }

        if let Some(content_type) = parsed.get("type").and_then(Value::as_str) {
            match content_type {
                "response.output_text.delta" => {
                    if parsed
                        .get("delta")
                        .and_then(Value::as_str)
                        .is_some_and(|text| !text.is_empty())
                    {
                        return true;
                    }
                }
                "response.content_part.added" => {
                    if content_part_has_text(parsed.get("part")) {
                        return true;
                    }
                }
                "response.output_item.added" => {
                    if output_item_has_text(parsed.get("item")) {
                        return true;
                    }
                }
                _ => {}
            }
        }

        // OpenAI Chat Completions: `choices[].delta.content` non-empty.
        if let Some(choices) = parsed.get("choices").and_then(Value::as_array)
            && choices.iter().any(|choice| {
                choice
                    .get("delta")
                    .and_then(|delta| delta.get("content"))
                    .is_some_and(content_is_text)
            })
        {
            return true;
        }

        // Gemini: a candidate part with non-empty text.
        if let Some(candidates) = parsed.get("candidates").and_then(Value::as_array)
            && candidates.iter().any(|candidate| {
                candidate
                    .get("content")
                    .and_then(|content| content.get("parts"))
                    .and_then(Value::as_array)
                    .is_some_and(|parts| {
                        parts.iter().any(|part| {
                            part.get("text")
                                .and_then(Value::as_str)
                                .is_some_and(|text| !text.is_empty())
                        })
                    })
            })
        {
            return true;
        }

        false
    }

    /// Accumulate content from content_block_delta events - matches ssl_log_analyzer.py logic
    fn accumulate_content(
        accumulator: &mut SSEAccumulator,
        events: &[SSEEvent],
        capture_ns: u64,
        debug: bool,
    ) {
        let mut chunk_text_parts = Vec::new();

        for event in events {
            if accumulator.first_content_time.is_none() && Self::event_has_content_token(event) {
                accumulator.first_content_time = Some(capture_ns);
            }
            // Metadata and unknown extensions are retained in `events`, too.
            // Count their wire bytes even when no display text is produced.
            // Include fixed overhead so a flood of tiny frames is bounded.
            let retained_bytes = event.data.as_ref().map_or_else(
                || {
                    event
                        .parsed_data
                        .as_ref()
                        .map_or(0, |value| value.to_string().len())
                },
                String::len,
            );
            accumulator.payload_bytes = accumulator
                .payload_bytes
                .saturating_add(retained_bytes)
                .saturating_add(event.event.as_ref().map_or(0, String::len))
                .saturating_add(std::mem::size_of::<SSEEvent>());
            accumulator.events.push(event.clone());

            // Every provider carries its stable response id in a different
            // place (Anthropic `message_start`, Responses `response.id`,
            // Gemini `responseId`, Chat chunk `id`); use whichever this event
            // exposes so native tool-only streams also record a message id.
            if accumulator.message_id.is_none() {
                accumulator.message_id = Self::extract_message_id(std::slice::from_ref(event));
            }

            // Determine event type: prefer event field, fall back to parsed_data.type
            let event_type = event
                .event
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    event
                        .parsed_data
                        .as_ref()
                        .and_then(|pd| pd.get("type"))
                        .and_then(|v| v.as_str())
                });

            if let Some(event_type) = event_type {
                if debug {
                    eprintln!("[DEBUG]   Processing event type: {}", event_type);
                }

                match event_type {
                    "message_start" => {
                        accumulator.has_message_start = true;
                        if debug {
                            eprintln!("[DEBUG]     Found message_start, has_message_start=true");
                        }
                    }
                    "content_block_start" => {
                        // Track the content block index for per-block JSON accumulation
                        if let Some(parsed_data) = &event.parsed_data
                            && let Some(index) = parsed_data.get("index").and_then(|v| v.as_u64())
                        {
                            accumulator.current_block_index = Some(index as usize);
                            if debug {
                                eprintln!("[DEBUG]     content_block_start index={}", index);
                            }
                        }
                    }
                    "content_block_delta" => {
                        // Handle deltas - matches ssl_log_analyzer.py logic
                        if let Some(parsed_data) = &event.parsed_data {
                            // Prefer the delta's own index, fall back to current_block_index
                            let block_index = parsed_data
                                .get("index")
                                .and_then(|v| v.as_u64())
                                .map(|v| v as usize)
                                .or(accumulator.current_block_index)
                                .unwrap_or(0);

                            if let Some(delta) = parsed_data.get("delta") {
                                let mut text = String::new();

                                // Handle text delta
                                if delta.get("type").and_then(|v| v.as_str()) == Some("text_delta")
                                {
                                    if let Some(text_value) =
                                        delta.get("text").and_then(|v| v.as_str())
                                    {
                                        text = text_value.to_string();
                                        if debug {
                                            eprintln!(
                                                "[DEBUG]     Extracted text_delta: '{}'",
                                                text
                                            );
                                        }
                                    }
                                }
                                // Handle thinking delta
                                else if delta.get("type").and_then(|v| v.as_str())
                                    == Some("thinking_delta")
                                    && let Some(thinking_value) =
                                        delta.get("thinking").and_then(|v| v.as_str())
                                {
                                    accumulator.reasoning_chars += thinking_value.len();
                                    if debug {
                                        eprintln!(
                                            "[DEBUG]     Extracted thinking_delta: {} bytes",
                                            thinking_value.len()
                                        );
                                    }
                                }

                                if !text.is_empty() {
                                    chunk_text_parts.push(text.clone());
                                    accumulator.accumulated_text.push_str(&text);
                                }

                                // Handle JSON delta (partial_json) — per block index
                                if let Some(partial_json) =
                                    delta.get("partial_json").and_then(|v| v.as_str())
                                {
                                    accumulator
                                        .accumulated_json
                                        .entry(block_index)
                                        .or_default()
                                        .push_str(partial_json);
                                    if debug {
                                        eprintln!(
                                            "[DEBUG]     Extracted partial_json for block[{}]: '{}'",
                                            block_index, partial_json
                                        );
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        if debug {
                            eprintln!("[DEBUG]     Skipping event type: {}", event_type);
                        }
                    }
                }
            } else if let Some(parsed_data) = &event.parsed_data {
                // Neither an `event:` name nor a payload `type` — this is the
                // shape of an OpenAI Chat Completions chunk, whose payload is
                // `{"choices":[{"delta":{...}}]}`. Nothing above matches it, so
                // an OpenAI stream accumulated zero content and its finalize
                // was then discarded as "no meaningful content".
                Self::accumulate_openai_delta(accumulator, parsed_data, debug);
            } else if debug {
                eprintln!("[DEBUG]   Event with no type field");
            }
        }

        if debug && !chunk_text_parts.is_empty() {
            eprintln!(
                "[DEBUG]   Accumulated {} text parts: {:?}",
                chunk_text_parts.len(),
                chunk_text_parts
            );
        }
    }

    /// Accumulate one OpenAI Chat Completions chunk.
    ///
    /// The payload shape is `{"choices":[{"delta":{…}}]}`. Two kinds of delta
    /// matter:
    ///
    /// * `delta.content` — assistant text. `delta.reasoning_content` is the
    ///   same thing for reasoning models (DeepSeek streams it separately), so
    ///   it is appended to the same buffer rather than dropped.
    /// * `delta.tool_calls[]` — tool calls arrive fragmented: `function.name`
    ///   once, then `function.arguments` spread over many chunks. Arguments are
    ///   keyed by `index`, the same keying `content_block_delta` uses for
    ///   `partial_json`, so a multi-tool response keeps its blocks apart.
    ///
    /// Anthropic's `content_block_*` events never reach here: they carry an
    /// `event:` name or a payload `type`, so the caller routes them above.
    fn accumulate_openai_delta(accumulator: &mut SSEAccumulator, parsed_data: &Value, debug: bool) {
        let Some(choices) = parsed_data.get("choices").and_then(|v| v.as_array()) else {
            return;
        };

        // Record the stream id so the merged event carries it. Anthropic sets
        // this from its `message_start` event, which OpenAI streams do not
        // have, so it has to be picked up from any chunk instead.
        if accumulator.message_id.is_none()
            && let Some(id) = parsed_data.get("id").and_then(|v| v.as_str())
        {
            accumulator.message_id = Some(id.to_string());
        }

        for choice in choices {
            let Some(delta) = choice.get("delta") else {
                continue;
            };

            if let Some(reasoning) = delta.get("reasoning_content").and_then(|v| v.as_str())
                && !reasoning.is_empty()
            {
                accumulator.reasoning_chars += reasoning.len();
            }
            for key in ["content"] {
                if let Some(text) = delta.get(key).and_then(|v| v.as_str())
                    && !text.is_empty()
                {
                    accumulator.accumulated_text.push_str(text);
                    if debug {
                        eprintln!("[DEBUG]     OpenAI delta.{}: '{}'", key, text);
                    }
                }
            }

            let Some(tool_calls) = delta.get("tool_calls").and_then(|v| v.as_array()) else {
                continue;
            };

            for call in tool_calls {
                let block_index = call
                    .get("index")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize)
                    .or(accumulator.current_block_index)
                    .unwrap_or(0);
                accumulator.current_block_index = Some(block_index);

                let Some(function) = call.get("function") else {
                    continue;
                };

                if debug && let Some(name) = function.get("name").and_then(|v| v.as_str()) {
                    eprintln!(
                        "[DEBUG]     OpenAI tool_calls[{}].name = {}",
                        block_index, name
                    );
                }

                if let Some(args) = function.get("arguments").and_then(|v| v.as_str()) {
                    accumulator
                        .accumulated_json
                        .entry(block_index)
                        .or_default()
                        .push_str(args);
                }
            }
        }
    }

    /// Create merged event from accumulated SSE content
    fn create_merged_event(
        connection_id: String,
        accumulator: &SSEAccumulator,
        original_event: &Event,
    ) -> Event {
        // Process JSON content from per-block-index accumulated JSON
        let json_content = if !accumulator.accumulated_json.is_empty() {
            // Build per-block JSON in index order
            let mut indices: Vec<usize> = accumulator.accumulated_json.keys().copied().collect();
            indices.sort();
            let combined: String = indices
                .iter()
                .filter_map(|idx| accumulator.accumulated_json.get(idx))
                .fold(String::new(), |mut acc, s| {
                    acc.push_str(s);
                    acc
                });
            match serde_json::from_str::<Value>(&combined) {
                Ok(parsed_json) => serde_json::to_string_pretty(&parsed_json).unwrap_or(combined),
                Err(_) => combined,
            }
        } else {
            String::new()
        };

        // Text content is always available
        let text_content = accumulator.accumulated_text.clone();

        // Convert SSE events to JSON format
        let sse_events_json: Vec<Value> = accumulator
            .events
            .iter()
            .map(|e| {
                json!({
                    "event": e.event,
                    "data": e.data,
                    "id": e.id,
                    "parsed_data": e.parsed_data,
                    "raw_data": e.raw_data
                })
            })
            .collect();

        // Calculate total size from both content types
        let total_size = json_content.len() + text_content.len() + accumulator.reasoning_chars;

        // Create SSE processor event with timing information
        let sse_processor_event = SSEProcessorEvent::new(
            connection_id,
            accumulator.message_id.clone(),
            accumulator.start_time,
            accumulator.end_time,
            original_event
                .data
                .get("original_source")
                .and_then(Value::as_str)
                .unwrap_or(original_event.source.as_str())
                .to_string(),
            original_event
                .data
                .get("function")
                .unwrap_or(&json!("unknown"))
                .as_str()
                .unwrap_or("unknown")
                .to_string(),
            original_event
                .data
                .get("tid")
                .unwrap_or(&json!(0))
                .as_u64()
                .unwrap_or(0),
            json_content,
            text_content,
            total_size,
            accumulator.events.len(),
            accumulator.has_message_start,
            sse_events_json,
        )
        .with_first_content_time(accumulator.first_content_time);

        // Convert to framework Event
        sse_processor_event
            .with_reasoning_chars(accumulator.reasoning_chars)
            .to_event(original_event)
    }
}

#[async_trait]
impl Analyzer for SSEProcessor {
    async fn process(&mut self, stream: EventStream) -> Result<EventStream, AnalyzerError> {
        self.debug_print("[DEBUG] SSEProcessor: Starting SSE event processing");

        let state = SseProcessState {
            inner: stream,
            buffers: Arc::clone(&self.sse_buffers),
            frames: HashMap::new(),
            pending: VecDeque::new(),
            finished: false,
            debug: self.debug,
            timeout_ns: self.timeout_ms * 1_000_000,
        };

        let processed_stream = futures::stream::unfold(state, |mut state| async move {
            loop {
                if let Some(event) = state.pending.pop_front() {
                    return Some((event, state));
                }
                if state.finished {
                    return None;
                }
                match state.inner.next().await {
                    Some(event) => state.handle_event(event),
                    None => state.finish(),
                }
            }
        });

        Ok(Box::pin(processed_stream))
    }

    fn name(&self) -> &str {
        "SSEProcessor"
    }
}

/// OpenAI-style `content` may be a bare string or an array of text parts.
fn content_is_text(content: &Value) -> bool {
    match content {
        Value::String(text) => !text.is_empty(),
        Value::Array(parts) => parts.iter().any(content_is_text),
        Value::Object(part) => part
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty()),
        _ => false,
    }
}

fn content_part_has_text(part: Option<&Value>) -> bool {
    let Some(part) = part else {
        return false;
    };
    let is_text = part
        .get("type")
        .and_then(Value::as_str)
        .is_none_or(|part_type| matches!(part_type, "output_text" | "text"));
    is_text
        && part
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty())
}

fn output_item_has_text(item: Option<&Value>) -> bool {
    let Some(item) = item else {
        return false;
    };
    item.get("content")
        .and_then(Value::as_array)
        .is_some_and(|parts| parts.iter().any(|part| content_part_has_text(Some(part))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::stream;

    /// Eviction must be reproducible: when two accumulators share a
    /// `last_update`, the victim is chosen by key order, never by HashMap
    /// iteration order (which is seed-randomised per process). The victim
    /// decides which LLM response loses its partial state, so a random pick
    /// makes the same capture analyse differently across runs.
    #[test]
    fn oldest_accumulator_eviction_breaks_ties_by_key() {
        // Insertion order must not matter: build the same tied set in two
        // different orders and require the same victim. Without a key
        // tie-break the HashMap's iteration order decides, so the two orders
        // can disagree within one process (and always can across processes).
        for order in [
            ["stream-b", "stream-a", "stream-c"],
            ["stream-c", "stream-a", "stream-b"],
        ] {
            let mut buffers: HashMap<String, SSEAccumulator> = HashMap::new();
            for key in order {
                buffers.insert(key.into(), SSEAccumulator::new(7));
            }
            assert_eq!(
                oldest_llm_accumulator(&buffers),
                Some("stream-a".to_string()),
                "tied last_update must resolve to the smallest key regardless of insertion order {order:?}"
            );
        }
        let mut buffers: HashMap<String, SSEAccumulator> = HashMap::new();
        buffers.insert("stream-c".into(), SSEAccumulator::new(9));
        buffers.insert("stream-a".into(), SSEAccumulator::new(7));
        buffers.insert("stream-b".into(), SSEAccumulator::new(7));

        buffers.insert("stream-0".into(), SSEAccumulator::new(1));
        assert_eq!(
            oldest_llm_accumulator(&buffers),
            Some("stream-0".to_string()),
            "an older update always outranks the tie-break"
        );
    }

    /// One SSL read carrying `body`, as the SSL runner delivers it.
    fn ssl_event(tid: u64, body: &str) -> Event {
        Event::new_with_timestamp(
            1,
            "ssl".to_string(),
            42,
            "node".to_string(),
            json!({ "pid": 4242, "tid": tid, "function": "SSL_read", "data": body }),
        )
    }

    fn ssl_event_at(timestamp: u64, tid: u64, body: &str) -> Event {
        Event::new_with_timestamp(
            timestamp,
            "ssl".to_string(),
            42,
            "node".to_string(),
            json!({ "pid": 4242, "tid": tid, "function": "SSL_read", "data": body }),
        )
    }

    fn http_parser_event(body: &str) -> Event {
        Event::new_with_timestamp(
            1,
            "http_parser".to_string(),
            43,
            "python".to_string(),
            json!({
                "pid": 4243,
                "tid": 4243,
                "message_type": "response",
                "status_code": 200,
                "headers": {"content-type": "text/event-stream; charset=utf-8"},
                "body": body,
                "original_source": "process",
            }),
        )
    }

    fn first_content_time(event: &Event) -> Option<u64> {
        event
            .data
            .get("first_content_time")
            .and_then(|v| v.as_u64())
    }

    async fn run(chunks: Vec<Event>) -> Vec<Event> {
        let mut processor = SSEProcessor::new_with_timeout(30_000);
        processor
            .process(Box::pin(stream::iter(chunks)))
            .await
            .unwrap()
            .collect()
            .await
    }

    fn merged(out: &[Event]) -> Vec<&Event> {
        out.iter().filter(|e| e.source == "sse_processor").collect()
    }

    fn text_of(event: &Event) -> &str {
        event
            .data
            .get("text_content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
    }

    // ── OpenAI Chat Completions (DeepSeek, OpenClaw) ────────────────────

    /// OpenAI streams carry no `event:` line at all and terminate with a bare
    /// `data: [DONE]` sentinel. A finalize rule that only inspects the `event`
    /// field can therefore never fire, and the stream used to sit in the
    /// buffer until the idle timeout discarded it.
    #[tokio::test]
    async fn plaintext_http_parser_response_feeds_sse_processor() {
        let body = concat!(
            "data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",",
            "\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hello\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let out = run(vec![http_parser_event(body)]).await;
        let merged = merged(&out);
        assert!(
            !merged.is_empty(),
            "plaintext HTTP/SSE response must be parsed: {out:?}"
        );
        assert_eq!(merged[0].data["original_source"], "process");
        assert!(text_of(merged[0]).contains("hello"));
    }

    #[tokio::test]
    async fn openai_stream_finalizes_on_done_sentinel() {
        let chunks = vec![
            ssl_event(
                7,
                "data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"}}]}\n\n",
            ),
            ssl_event(
                7,
                "data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"}}]}\n\n",
            ),
            ssl_event(7, "data: [DONE]\n\n"),
        ];

        let out = run(chunks).await;
        let merged = merged(&out);

        assert_eq!(
            merged.len(),
            1,
            "an OpenAI stream must produce exactly one merged event"
        );
        assert_eq!(text_of(merged[0]), "Hello");
    }

    /// `delta.tool_calls[]` arrives fragmented: `function.name` once, then
    /// `function.arguments` split across many chunks, keyed by `index`.
    /// Nothing accumulated these before, so an OpenAI tool call produced an
    /// empty `json_content`.
    #[tokio::test]
    async fn openai_tool_call_arguments_accumulate_by_index() {
        let chunks = vec![
            ssl_event(
                8,
                "data: {\"id\":\"chatcmpl-2\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"exec\",\"arguments\":\"{\\\"code\\\":\"}}]}}]}\n\n",
            ),
            ssl_event(
                8,
                "data: {\"id\":\"chatcmpl-2\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"ls /tmp\\\"}\"}}]}}]}\n\n",
            ),
            ssl_event(8, "data: [DONE]\n\n"),
        ];

        let out = run(chunks).await;
        let merged = merged(&out);
        assert_eq!(merged.len(), 1, "tool-call stream must finalize");

        let json_content = merged[0]
            .data
            .get("json_content")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            json_content.contains("ls /tmp"),
            "accumulated tool arguments must be present, got {json_content:?}"
        );
    }

    /// The stream id must drive the accumulator key, otherwise two responses
    /// multiplexed onto one tid merge into a single buffer.
    #[tokio::test]
    async fn openai_message_id_becomes_connection_id() {
        let chunks = vec![
            ssl_event(
                9,
                "data: {\"id\":\"chatcmpl-xyz\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n",
            ),
            ssl_event(9, "data: [DONE]\n\n"),
        ];

        let out = run(chunks).await;
        let merged = merged(&out);
        assert_eq!(merged.len(), 1);
        assert_eq!(
            merged[0].data.get("message_id").and_then(|v| v.as_str()),
            Some("chatcmpl-xyz")
        );
    }

    // ── Anthropic Messages (Claude Code) — must not regress ─────────────

    #[tokio::test]
    async fn anthropic_message_stop_still_finalizes() {
        let chunks = vec![
            ssl_event(
                1,
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\"}}\n\n",
            ),
            ssl_event(
                1,
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\n",
            ),
            ssl_event(
                1,
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
            ),
        ];

        let out = run(chunks).await;
        let merged = merged(&out);

        assert_eq!(merged.len(), 1, "Anthropic stream must still finalize");
        assert_eq!(text_of(merged[0]), "Hello");
        assert_eq!(
            merged[0].data.get("message_id").and_then(|v| v.as_str()),
            Some("msg_1")
        );
        assert_eq!(
            merged[0]
                .data
                .get("has_message_start")
                .and_then(|v| v.as_bool()),
            Some(true)
        );
    }

    #[tokio::test]
    async fn anthropic_stream_without_message_stop_is_not_finalized() {
        let chunks = vec![
            ssl_event(
                2,
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_2\"}}\n\n",
            ),
            ssl_event(
                2,
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"partial\"}}\n\n",
            ),
        ];

        let out = run(chunks).await;
        assert!(
            merged(&out).is_empty(),
            "an unterminated Anthropic stream must not emit a merged event"
        );
    }

    #[tokio::test]
    async fn thinking_is_counted_but_never_becomes_assistant_content() {
        let chunks = vec![
            ssl_event_at(
                10,
                72,
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_reason\"}}\n\n",
            ),
            ssl_event_at(
                20,
                72,
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hidden\"}}\n\n",
            ),
            ssl_event_at(
                30,
                72,
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\n",
            ),
            ssl_event_at(
                40,
                72,
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
            ),
        ];
        let out = run(chunks).await;
        let events = merged(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(
            text_of(events[0]),
            "Hello",
            "reasoning must not be merged into assistant content"
        );
        assert_eq!(
            events[0]
                .data
                .get("reasoning_chars")
                .and_then(|v| v.as_u64()),
            Some(6),
            "witnessed reasoning bytes are counted separately"
        );
    }

    #[tokio::test]
    async fn first_content_token_ignores_anthropic_thinking_and_metadata() {
        let chunks = vec![
            ssl_event_at(
                10,
                70,
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_ttft\",\"usage\":{\"input_tokens\":5}}}\n\n",
            ),
            ssl_event_at(
                20,
                70,
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hidden\"}}\n\n",
            ),
            ssl_event_at(
                30,
                70,
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\n",
            ),
            ssl_event_at(
                40,
                70,
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
            ),
        ];
        let out = run(chunks).await;
        let events = merged(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(
            first_content_time(events[0]),
            Some(30),
            "thinking and metadata frames are not content tokens"
        );
    }

    #[tokio::test]
    async fn first_content_token_is_null_for_tool_json_only_streams() {
        let chunks = vec![
            ssl_event_at(
                10,
                71,
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_tool\"}}\n\n",
            ),
            ssl_event_at(
                20,
                71,
                "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"Bash\"}}\n\n",
            ),
            ssl_event_at(
                30,
                71,
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"command\\\":\\\"ls\\\"}\"}}\n\n",
            ),
            ssl_event_at(
                40,
                71,
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
            ),
        ];
        let out = run(chunks).await;
        let events = merged(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(
            first_content_time(events[0]),
            None,
            "tool arguments are not first content tokens"
        );
    }

    #[tokio::test]
    async fn first_content_token_supports_openai_and_gemini_text() {
        let openai = vec![
            ssl_event_at(
                15,
                72,
                "data: {\"id\":\"chatcmpl_ttft\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\"}}]}\n\n",
            ),
            ssl_event_at(
                25,
                72,
                "data: {\"id\":\"chatcmpl_ttft\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"}}]}\n\n",
            ),
            ssl_event_at(35, 72, "data: [DONE]\n\n"),
        ];
        let out = run(openai).await;
        let events = merged(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(first_content_time(events[0]), Some(25));

        let gemini = vec![ssl_event_at(
            12,
            73,
            "data: {\"responseId\":\"gemini_ttft\",\"candidates\":[{\"index\":0,\"content\":{\"parts\":[{\"text\":\"Gemini\"}]},\"finishReason\":\"STOP\"}]}\n\n",
        )];
        let out = run(gemini).await;
        let events = merged(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(first_content_time(events[0]), Some(12));
    }
}
