// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Protocol-neutral metadata call observations.
//!
//! The analyzer annotates the existing event under
//! `data.call_observations`; it never creates a synthetic event, pairs a
//! request with a response, or derives responsibility. LLM observations come
//! only from normalized `http_parser` responses and `sse_processor` frames.
//! MCP observations come from JSON-RPC request/result/error/notification
//! frames and from bounded stdio framing.

mod llm;
mod mcp;
mod types;

use crate::framework::analyzers::{Analyzer, AnalyzerError};
use crate::framework::core::Event;
use crate::framework::runners::EventStream;
use async_trait::async_trait;
use futures::stream::StreamExt;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

pub use types::*;

/// Request-path classifier used by the telemetry projection to decide which
/// HTTP request events start an LLM exchange. Structural, never host-based.
pub(crate) use llm::is_llm_path;

const MAX_OBSERVATIONS_PER_EVENT: usize = 128;
const MAX_PENDING_REQUESTS: usize = 1024;
const MAX_PATH_BYTES: usize = 2048;

/// Bounded request-path index used to give an error/response event the path
/// its request carried. HTTP response events do not repeat the request path;
/// without this, a 401/500 provider error body cannot be attributed to a
/// provider and silently produces no call observation.
#[derive(Default)]
struct RequestIndex {
    paths: HashMap<(u32, u64, u64), String>,
    order: VecDeque<(u32, u64, u64)>,
}

impl RequestIndex {
    fn key(event: &Event) -> Option<(u32, u64, u64)> {
        let data = &event.data;
        let tls = data.get("captured_tls");
        let pid = tls
            .and_then(|value| value.get("pid"))
            .and_then(Value::as_u64)
            .and_then(|pid| u32::try_from(pid).ok())
            .unwrap_or(event.pid);
        let ssl_ptr = tls
            .and_then(|value| value.get("ssl_ptr"))
            .and_then(Value::as_u64)
            .filter(|ssl_ptr| *ssl_ptr != 0);
        let tid = data.get("tid").and_then(Value::as_u64).unwrap_or(0);
        if pid == 0 {
            return None;
        }
        // A TLS connection can move between threads; ssl_ptr is the stable
        // key. Non-TLS captures fall back to (pid, tid).
        match ssl_ptr {
            Some(ssl_ptr) => Some((pid, ssl_ptr, 0)),
            None if tid != 0 => Some((pid, 0, tid)),
            None => Some((pid, 0, 0)),
        }
    }

    fn record(&mut self, key: (u32, u64, u64), path: &str) {
        if path.is_empty() || path.len() > MAX_PATH_BYTES {
            return;
        }
        if self.paths.insert(key, path.to_string()).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > MAX_PENDING_REQUESTS {
            if let Some(oldest) = self.order.pop_front() {
                self.paths.remove(&oldest);
            }
        }
    }

    fn take(&mut self, key: (u32, u64, u64)) -> Option<String> {
        let path = self.paths.remove(&key);
        if path.is_some() {
            self.order.retain(|candidate| *candidate != key);
        }
        path
    }
}

/// Annotate events with bounded, metadata-only protocol call observations.
pub struct CallObservationAnalyzer {
    stdio: Arc<Mutex<mcp::StdioFramer>>,
    requests: Arc<Mutex<RequestIndex>>,
}

impl CallObservationAnalyzer {
    pub fn new() -> Self {
        Self {
            stdio: Arc::new(Mutex::new(mcp::StdioFramer::new())),
            requests: Arc::new(Mutex::new(RequestIndex::default())),
        }
    }
}

impl Default for CallObservationAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Analyzer for CallObservationAnalyzer {
    async fn process(&mut self, stream: EventStream) -> Result<EventStream, AnalyzerError> {
        let stdio = Arc::clone(&self.stdio);
        let requests = Arc::clone(&self.requests);
        let processed = stream.map(move |mut event| {
            if let (Ok(mut framer), Ok(mut requests)) = (stdio.lock(), requests.lock()) {
                annotate(&mut event, &mut framer, &mut requests);
            }
            event
        });
        Ok(Box::pin(processed))
    }

    fn name(&self) -> &str {
        "call_observation"
    }
}

fn annotate(event: &mut Event, framer: &mut mcp::StdioFramer, requests: &mut RequestIndex) {
    let mut observations = Vec::new();
    let mut issues = Issues::default();

    match event.source.as_str() {
        "http_parser" => {
            let is_request =
                event.data.get("message_type").and_then(Value::as_str) == Some("request");
            if is_request {
                if let Some(key) = RequestIndex::key(event)
                    && let Some(path) = event.data.get("path").and_then(Value::as_str)
                {
                    requests.record(key, path);
                }
                // A request is not an LLM response observation, but it can be
                // an MCP JSON-RPC request over HTTP.
                mcp::from_http_event(event, &mut observations, &mut issues);
            } else {
                let request_path = RequestIndex::key(event).and_then(|key| requests.take(key));
                let llm_handled = llm::from_http_event(
                    event,
                    &mut observations,
                    &mut issues,
                    request_path.as_deref(),
                );
                if !llm_handled {
                    mcp::from_http_event(event, &mut observations, &mut issues);
                }
            }
        }
        "sse_processor" => {
            if !llm::from_sse_event(event, &mut observations, &mut issues) {
                mcp::from_sse_event(event, &mut observations, &mut issues);
            }
        }
        "stdio" => framer.observe(event, &mut observations, &mut issues),
        "process"
            if event
                .data
                .as_object()
                .is_some_and(|object| mcp::is_lifecycle(object, "")) =>
        {
            framer.observe(event, &mut observations, &mut issues)
        }
        "ssl" | "process"
            if event.data.get("event").and_then(Value::as_str) == Some("CAPTURE_HEALTH") =>
        {
            framer.observe(event, &mut observations, &mut issues)
        }
        _ => return,
    }

    // A redacted frame's arguments are no longer the captured invocation:
    // a digest over redacted text would be a false join witness.
    if event.data.get("redaction").is_some() {
        for observation in &mut observations {
            observation.arguments_digest = None;
            for call in &mut observation.tool_calls {
                call.arguments_digest = None;
            }
        }
    }

    let mut diagnostic = issues.diagnostic();
    if observations.len() > MAX_OBSERVATIONS_PER_EVENT {
        observations.truncate(MAX_OBSERVATIONS_PER_EVENT);
        issues.limit = true;
        diagnostic = issues.diagnostic();
    }
    if observations.is_empty() && diagnostic.is_none() {
        return;
    }

    let Some(object) = event.data.as_object_mut() else {
        return;
    };
    if let Some(diagnostic) = diagnostic {
        object.insert(
            "call_observation_diagnostic".to_string(),
            Value::String(diagnostic.as_str().to_string()),
        );
    }
    if observations.is_empty() {
        return;
    }

    let mut existing: Vec<Value> = object
        .get("call_observations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let remaining = MAX_OBSERVATIONS_PER_EVENT.saturating_sub(existing.len());
    if existing.len() > MAX_OBSERVATIONS_PER_EVENT {
        existing.truncate(MAX_OBSERVATIONS_PER_EVENT);
    }
    if observations.len() > remaining {
        object.insert(
            "call_observation_diagnostic".to_string(),
            Value::String(Diagnostic::Limit.as_str().to_string()),
        );
    }
    for observation in observations.into_iter().take(remaining) {
        match serde_json::to_value(observation) {
            Ok(value) => existing.push(value),
            Err(_) => {
                object.insert(
                    "call_observation_diagnostic".to_string(),
                    Value::String(Diagnostic::Invalid.as_str().to_string()),
                );
            }
        }
    }
    object.insert("call_observations".to_string(), Value::Array(existing));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn annotate_event(event: &mut Event) {
        annotate(
            event,
            &mut mcp::StdioFramer::new(),
            &mut RequestIndex::default(),
        );
    }

    fn annotate_pair(request: &mut Event, response: &mut Event) {
        let mut requests = RequestIndex::default();
        let mut framer = mcp::StdioFramer::new();
        annotate(request, &mut framer, &mut requests);
        annotate(response, &mut framer, &mut requests);
    }

    fn observations(event: &Event) -> Vec<CallObservation> {
        serde_json::from_value(
            event
                .data
                .get("call_observations")
                .cloned()
                .unwrap_or_else(|| json!([])),
        )
        .expect("call observations")
    }

    fn http_response(status: u16, path: &str, body: Value) -> Event {
        Event::new_with_timestamp(
            1_000,
            "http_parser".to_string(),
            42,
            "agent".to_string(),
            json!({
                "message_type": "response",
                "status_code": status,
                "path": path,
                "body": body.to_string(),
            }),
        )
    }

    fn http_request(path: &str, body: Value) -> Event {
        Event::new_with_timestamp(
            1_000,
            "http_parser".to_string(),
            42,
            "agent".to_string(),
            json!({
                "message_type": "request",
                "path": path,
                "body": body.to_string(),
            }),
        )
    }

    fn sse_event(frames: Vec<Value>) -> Event {
        Event::new_with_timestamp(
            2_000,
            "sse_processor".to_string(),
            42,
            "agent".to_string(),
            json!({ "sse_events": frames }),
        )
    }

    fn frame(event: &str, data: Value) -> Value {
        json!({ "event": event, "data": data.to_string(), "parsed_data": data })
    }

    #[test]
    fn response_error_keeps_the_observed_provider_and_does_not_guess_orphans() {
        let mut event = sse_event(vec![
            frame(
                "response.created",
                json!({"type":"response.created", "response": {
                    "id":"synthetic-error-response", "model":"synthetic-model", "status":"in_progress"
                }}),
            ),
            frame(
                "error",
                json!({"type":"error", "code":"synthetic", "message":"do not export this body"}),
            ),
        ]);
        annotate_event(&mut event);
        let calls = observations(&event);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].protocol, CallProtocol::OpenAiResponses);
        assert_eq!(calls[0].status, CallStatus::Error);
        assert_eq!(
            calls[0].response_id.as_deref(),
            Some("synthetic-error-response")
        );
        assert!(
            !serde_json::to_string(&calls)
                .unwrap()
                .contains("do not export")
        );
        let mut orphan = sse_event(vec![frame("error", json!({"type":"error"}))]);
        annotate_event(&mut orphan);
        assert!(
            observations(&orphan).is_empty(),
            "a generic error cannot identify a provider"
        );
    }

    #[test]
    fn absent_termination_is_not_a_completed_non_streaming_generation() {
        for (path, body) in [
            (
                "/v1/messages",
                json!({"type":"message", "id":"a", "content":[]}),
            ),
            (
                "/v1/chat/completions",
                json!({"id":"c", "choices":[{"message":{}}]}),
            ),
            (
                "/v1/responses",
                json!({"id":"r", "object":"response", "output":[]}),
            ),
            (
                "/v1beta/models/synthetic:generateContent",
                json!({"responseId":"g", "candidates":[{"content":{}}]}),
            ),
        ] {
            let mut event = http_response(200, path, body);
            annotate_event(&mut event);
            let calls = observations(&event);
            assert_eq!(calls.len(), 1, "{path}");
            assert_ne!(calls[0].status, CallStatus::Completed, "{path}");
        }
    }

    #[tokio::test]
    async fn real_process_lifecycle_prevents_cross_generation_stdio_reassembly() {
        for process_pid in [5150, 99] {
            let frame = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n";
            let lifecycle = Event::new_with_timestamp(
                2,
                "process".into(),
                process_pid,
                "agent".into(),
                json!({"event":"EXEC", "pid":process_pid}),
            );
            let input = futures::stream::iter(vec![
                stdio_event(1, "WRITE", 1, Some("pipe:[1]"), Some(&frame[..20])),
                lifecycle,
                stdio_event(3, "WRITE", 1, Some("pipe:[1]"), Some(&frame[20..])),
            ]);
            let mut analyzer = CallObservationAnalyzer::new();
            let output: Vec<_> = analyzer
                .process(Box::pin(input))
                .await
                .unwrap()
                .collect()
                .await;
            let count: usize = output.iter().map(|event| observations(event).len()).sum();
            assert_eq!(
                count,
                usize::from(process_pid != 5150),
                "only the owning process lifecycle invalidates its partial frames"
            );
        }
    }

    #[tokio::test]
    async fn pending_stdio_and_real_capture_loss_remain_visible() {
        let frame = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n";
        for lost in [0, 1] {
            let health = Event::new_with_timestamp(
                2,
                "ssl".into(),
                0,
                "".into(),
                json!({"event":"CAPTURE_HEALTH", "health":{"sources":{"Stdio:1":{"lost":lost}}}}),
            );
            let input = futures::stream::iter(vec![
                stdio_event(1, "WRITE", 1, None, Some(&frame[..20])),
                health,
                stdio_event(3, "WRITE", 1, None, Some(&frame[20..])),
            ]);
            let mut analyzer = CallObservationAnalyzer::new();
            let output: Vec<_> = analyzer
                .process(Box::pin(input))
                .await
                .unwrap()
                .collect()
                .await;
            assert_eq!(
                output[0].data["call_observation_diagnostic"], "incomplete",
                "a buffered frame is visibly incomplete even if input ends here"
            );
            assert_eq!(
                output
                    .iter()
                    .map(|event| observations(event).len())
                    .sum::<usize>(),
                usize::from(lost == 0)
            );
        }
    }

    fn stdio_event(
        timestamp: u64,
        direction: &str,
        fd: i64,
        fd_target: Option<&str>,
        data: Option<&str>,
    ) -> Event {
        Event::new_with_timestamp(
            timestamp,
            "stdio".to_string(),
            5150,
            "mcp-server".to_string(),
            json!({
                "direction": direction,
                "timestamp_ns": timestamp,
                "pid": 5150,
                "fd": fd,
                "fd_target": fd_target,
                "len": data.map(str::len).unwrap_or(0),
                "copy_failed": false,
                "truncated": false,
                "data": data,
            }),
        )
    }

    #[test]
    fn anthropic_non_streaming_matches_the_golden_shape() {
        let mut event = http_response(
            200,
            "/v1/messages",
            json!({
                "id": "synthetic-response",
                "type": "message",
                "role": "assistant",
                "model": "synthetic-model",
                "content": [
                    {"type": "text", "text": "ignored"},
                    {"type": "tool_use", "id": "toolu_1", "name": "Read", "input": {"path": "/secret"}}
                ],
                "stop_reason": "tool_use",
                "usage": {"input_tokens": 10, "output_tokens": 2}
            }),
        );
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed.len(), 1);
        let golden: Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/call_observation_v1.json"
        ))
        .unwrap();
        assert_eq!(
            serde_json::to_value(&observed[0]).unwrap(),
            golden["observations"][0]["observation"]
        );
    }

    #[test]
    fn all_four_llm_providers_parse_response_metadata() {
        let mut chat = http_response(
            200,
            "/v1/chat/completions",
            json!({
                "id": "chatcmpl-1",
                "model": "gpt-synthetic",
                "choices": [{
                    "finish_reason": "tool_calls",
                    "message": {"tool_calls": [{"function": {"name": "shell"}}]}
                }],
                "usage": {
                    "prompt_tokens": 0,
                    "completion_tokens": 3,
                    "prompt_tokens_details": {"cached_tokens": 4}
                }
            }),
        );
        annotate_event(&mut chat);
        let observed = observations(&chat);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].protocol, CallProtocol::OpenAiChat);
        assert_eq!(observed[0].status, CallStatus::Completed);
        assert_eq!(observed[0].input_tokens, Some(0));
        assert_eq!(observed[0].output_tokens, Some(3));
        assert_eq!(observed[0].cache_read_input_tokens, Some(4));
        assert_eq!(observed[0].tool_names, vec!["shell"]);

        let mut responses = http_response(
            200,
            "/v1/responses",
            json!({
                "id": "resp-1",
                "object": "response",
                "model": "gpt-5-synthetic",
                "status": "completed",
                "output": [{
                    "type": "function_call",
                    "id": "fc_1",
                    "call_id": "call_1",
                    "name": "get_weather",
                    "arguments": "{}"
                }],
                "usage": {"input_tokens": 7, "output_tokens": 1}
            }),
        );
        annotate_event(&mut responses);
        let observed = observations(&responses);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].protocol, CallProtocol::OpenAiResponses);
        assert_eq!(observed[0].status, CallStatus::Completed);
        assert_eq!(observed[0].response_id.as_deref(), Some("resp-1"));
        assert_eq!(observed[0].tool_names, vec!["get_weather"]);

        let mut gemini = http_response(
            200,
            "/v1beta/models/gemini-synthetic:generateContent",
            json!({
                "responseId": "gemini-response",
                "modelVersion": "gemini-synthetic-001",
                "candidates": [{
                    "finishReason": "STOP",
                    "content": {"parts": [{"functionCall": {"name": "search", "args": {}}}]}
                }],
                "usageMetadata": {
                    "promptTokenCount": 9,
                    "candidatesTokenCount": 5,
                    "cachedContentTokenCount": 2
                }
            }),
        );
        annotate_event(&mut gemini);
        let observed = observations(&gemini);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].protocol, CallProtocol::Gemini);
        assert_eq!(observed[0].response_id.as_deref(), Some("gemini-response"));
        assert_eq!(observed[0].finish_reasons, vec!["stop"]);
        assert_eq!(observed[0].cache_read_input_tokens, Some(2));
        assert_eq!(observed[0].tool_names, vec!["search"]);
    }

    #[test]
    fn usage_missing_is_unknown_and_observed_zero_is_zero() {
        let mut missing = http_response(
            200,
            "/v1/messages",
            json!({
                "id": "msg-1",
                "type": "message",
                "model": "synthetic",
                "content": [],
                "stop_reason": "end_turn"
            }),
        );
        annotate_event(&mut missing);
        let observed = observations(&missing);
        assert_eq!(observed[0].input_tokens, None);
        assert_eq!(observed[0].output_tokens, None);
        assert_eq!(observed[0].cache_creation_input_tokens, None);

        let mut zero = http_response(
            200,
            "/v1/messages",
            json!({
                "id": "msg-2",
                "type": "message",
                "model": "synthetic",
                "content": [],
                "stop_reason": "end_turn",
                "usage": {
                    "input_tokens": 0,
                    "output_tokens": 0,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": 0
                }
            }),
        );
        annotate_event(&mut zero);
        let observed = observations(&zero);
        assert_eq!(observed[0].input_tokens, Some(0));
        assert_eq!(observed[0].output_tokens, Some(0));
        assert_eq!(observed[0].cache_creation_input_tokens, Some(0));
        assert_eq!(observed[0].cache_read_input_tokens, Some(0));
    }

    #[test]
    fn invalid_and_overflowing_counts_are_unknown_with_a_diagnostic() {
        let mut event = http_response(
            200,
            "/v1/messages",
            json!({
                "id": "msg-1",
                "type": "message",
                "model": "synthetic",
                "content": [],
                "stop_reason": "end_turn",
                "usage": {
                    "input_tokens": -1,
                    "output_tokens": 1.0e30
                }
            }),
        );
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed[0].input_tokens, None);
        assert_eq!(observed[0].output_tokens, None);
        assert_eq!(event.data["call_observation_diagnostic"], json!("invalid"));
    }

    #[test]
    fn anthropic_streaming_aggregates_once_from_usage_and_tool_frames() {
        let mut event = sse_event(vec![
            frame(
                "message_start",
                json!({
                    "type": "message_start",
                    "message": {
                        "id": "msg-stream",
                        "model": "claude-stream",
                        "usage": {
                            "input_tokens": 10,
                            "output_tokens": 1,
                            "cache_creation_input_tokens": 2,
                            "cache_read_input_tokens": 3
                        }
                    }
                }),
            ),
            frame(
                "content_block_start",
                json!({
                    "type": "content_block_start",
                    "index": 0,
                    "content_block": {"type": "tool_use", "name": "Read", "input": {}}
                }),
            ),
            frame(
                "message_delta",
                json!({
                    "type": "message_delta",
                    "delta": {"stop_reason": "tool_use"},
                    "usage": {"output_tokens": 2}
                }),
            ),
            frame("message_stop", json!({"type": "message_stop"})),
        ]);
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].protocol, CallProtocol::Anthropic);
        assert_eq!(observed[0].response_id.as_deref(), Some("msg-stream"));
        assert_eq!(observed[0].input_tokens, Some(10));
        assert_eq!(observed[0].output_tokens, Some(2));
        assert_eq!(observed[0].cache_creation_input_tokens, Some(2));
        assert_eq!(observed[0].cache_read_input_tokens, Some(3));
        assert_eq!(observed[0].tool_names, vec!["Read"]);
        assert_eq!(observed[0].finish_reasons, vec!["tool_use"]);
        assert!(observed[0].streaming);
        assert_eq!(observed[0].latency_ns, None);
        assert_eq!(observed[0].ttft_ns, None);
    }

    #[test]
    fn every_provider_usage_sse_frame_yields_one_response() {
        let mut chat = sse_event(vec![
            frame(
                "message",
                json!({
                    "id": "chatcmpl-sse",
                    "model": "gpt-sse",
                    "choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "function": {"name": "shell"}}]}, "finish_reason": null}]
                }),
            ),
            frame(
                "message",
                json!({
                    "id": "chatcmpl-sse",
                    "model": "gpt-sse",
                    "choices": [],
                    "usage": {
                        "prompt_tokens": 4,
                        "completion_tokens": 2,
                        "completion_tokens_details": {"reasoning_tokens": 1}
                    }
                }),
            ),
            json!({"event": "message", "data": "[DONE]"}),
        ]);
        annotate_event(&mut chat);
        let observed = observations(&chat);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].protocol, CallProtocol::OpenAiChat);
        assert_eq!(observed[0].input_tokens, Some(4));
        assert_eq!(observed[0].output_tokens, Some(2));
        assert_eq!(observed[0].reasoning_tokens, Some(1));
        assert_eq!(observed[0].tool_names, vec!["shell"]);
        assert_eq!(observed[0].status, CallStatus::Completed);

        let mut responses = sse_event(vec![
            frame(
                "response.created",
                json!({
                    "type": "response.created",
                    "response": {"id": "resp-sse", "object": "response", "model": "gpt-5", "status": "in_progress", "output": []}
                }),
            ),
            frame(
                "response.completed",
                json!({
                    "type": "response.completed",
                    "response": {
                        "id": "resp-sse",
                        "object": "response",
                        "model": "gpt-5",
                        "status": "completed",
                        "output": [{"type": "function_call", "call_id": "c1", "name": "get_weather"}],
                        "usage": {"input_tokens": 6, "output_tokens": 3}
                    }
                }),
            ),
        ]);
        annotate_event(&mut responses);
        let observed = observations(&responses);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].protocol, CallProtocol::OpenAiResponses);
        assert_eq!(observed[0].status, CallStatus::Completed);
        assert_eq!(observed[0].input_tokens, Some(6));
        assert_eq!(observed[0].tool_names, vec!["get_weather"]);

        let mut gemini = sse_event(vec![frame(
            "message",
            json!({
                "responseId": "gemini-sse",
                "modelVersion": "gemini-001",
                "candidates": [{
                    "finishReason": "STOP",
                    "content": {"parts": [{"functionCall": {"name": "search", "args": {}}}]}
                }],
                "usageMetadata": {"promptTokenCount": 8, "candidatesTokenCount": 1}
            }),
        )]);
        annotate_event(&mut gemini);
        let observed = observations(&gemini);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].protocol, CallProtocol::Gemini);
        assert_eq!(observed[0].input_tokens, Some(8));
        assert_eq!(observed[0].finish_reasons, vec!["stop"]);
    }

    #[test]
    fn usage_only_and_text_only_streams_are_observed_but_empty_events_are_not_invented() {
        let mut usage_only = sse_event(vec![
            frame(
                "message_start",
                json!({"type": "message_start", "message": {"id": "msg-usage", "model": "m", "usage": {"input_tokens": 1, "output_tokens": 0}}}),
            ),
            frame("message_stop", json!({"type": "message_stop"})),
        ]);
        annotate_event(&mut usage_only);
        assert_eq!(observations(&usage_only).len(), 1);
        assert_eq!(observations(&usage_only)[0].output_tokens, Some(0));

        let mut text_only = sse_event(vec![
            frame(
                "message_start",
                json!({"type": "message_start", "message": {"id": "msg-text", "model": "m"}}),
            ),
            frame(
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "hello"}}),
            ),
            frame("message_stop", json!({"type": "message_stop"})),
        ]);
        annotate_event(&mut text_only);
        assert_eq!(observations(&text_only).len(), 1);

        let mut discarded = sse_event(vec![]);
        annotate_event(&mut discarded);
        assert!(observations(&discarded).is_empty());
        assert!(discarded.data.get("call_observation_diagnostic").is_none());
    }

    #[test]
    fn reasoning_bytes_are_carried_into_the_observation() {
        let mut reasoned = sse_event(vec![
            frame(
                "message_start",
                json!({"type": "message_start", "message": {"id": "msg-reason", "model": "m"}}),
            ),
            frame("message_stop", json!({"type": "message_stop"})),
        ]);
        reasoned.data["reasoning_chars"] = json!(6);
        annotate_event(&mut reasoned);
        assert_eq!(
            observations(&reasoned)[0].reasoning_chars,
            Some(6),
            "reasoning volume is a witness, not assistant content"
        );
    }

    #[test]
    fn request_tool_declarations_never_become_calls() {
        let mut request = http_request(
            "/v1/messages",
            json!({
                "model": "synthetic",
                "messages": [{"role": "user", "content": "hi"}],
                "tools": [{"name": "Bash", "input_schema": {}}]
            }),
        );
        annotate_event(&mut request);
        assert!(observations(&request).is_empty());
        assert!(request.data.get("call_observations").is_none());

        let mut response = http_response(
            200,
            "/v1/messages",
            json!({
                "id": "msg-1",
                "type": "message",
                "model": "synthetic",
                "content": [{"type": "text", "text": "no call"}],
                "stop_reason": "end_turn",
                "tools": [{"name": "Bash"}],
                "usage": {"input_tokens": 1, "output_tokens": 1}
            }),
        );
        annotate_event(&mut response);
        assert!(observations(&response)[0].tool_names.is_empty());
    }

    #[test]
    fn mcp_http_request_notification_response_and_error_keep_ids_typed() {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {"name": "read_file", "arguments": {"path": "/tmp/secret", "token": "sk-secret"}}
        });
        let mut event = http_request("/mcp", request);
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].kind, CallKind::McpRequest);
        assert_eq!(observed[0].status, CallStatus::Observed);
        assert_eq!(observed[0].operation.as_deref(), Some("tools/call"));
        assert_eq!(
            observed[0].rpc_id.as_ref().unwrap().r#type,
            RpcIdType::Number
        );
        assert_eq!(observed[0].rpc_id.as_ref().unwrap().value, "7");
        assert_eq!(observed[0].tool_names, vec!["read_file"]);
        let annotation = format!("{:?}", event.data["call_observations"]);
        assert!(!annotation.contains("sk-secret"));
        assert!(!annotation.contains("/tmp/secret"));

        let mut notification = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "method": "notifications/progress"}),
        );
        annotate_event(&mut notification);
        let observed = observations(&notification);
        assert_eq!(observed[0].kind, CallKind::McpNotification);
        assert_eq!(observed[0].rpc_id, None);

        let mut list = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "id": 9, "method": "tools/list", "params": {"name": "not_a_call"}}),
        );
        annotate_event(&mut list);
        assert!(
            observations(&list)[0].tool_names.is_empty(),
            "only tools/call observes a tool name"
        );

        let mut null_id = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "id": null, "method": "tools/list"}),
        );
        annotate_event(&mut null_id);
        assert!(observations(&null_id).is_empty());
        assert_eq!(
            null_id.data["call_observation_diagnostic"],
            json!("invalid")
        );

        let mut response = http_response(
            200,
            "/mcp",
            json!({"jsonrpc": "2.0", "id": "req-a", "result": {"content": [{"text": "secret output"}]}}),
        );
        annotate_event(&mut response);
        let observed = observations(&response);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].kind, CallKind::McpResponse);
        assert_eq!(observed[0].status, CallStatus::Completed);
        assert_eq!(observed[0].operation, None);
        assert_eq!(
            observed[0].rpc_id.as_ref().unwrap().r#type,
            RpcIdType::String
        );
        assert_eq!(observed[0].rpc_id.as_ref().unwrap().value, "req-a");
        assert!(!format!("{:?}", response.data["call_observations"]).contains("secret output"));

        let mut error = http_response(
            200,
            "/mcp",
            json!({"jsonrpc": "2.0", "id": 8, "error": {"code": -32601, "message": "secret error"}}),
        );
        annotate_event(&mut error);
        let observed = observations(&error);
        assert_eq!(observed[0].status, CallStatus::Error);
        assert!(!format!("{:?}", error.data["call_observations"]).contains("secret error"));
    }

    #[test]
    fn mcp_rpc_ids_keep_signed_unsigned_and_string_types_distinct() {
        let mut negative = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "id": -7, "method": "tools/call", "params": {"name": "shell"}}),
        );
        annotate_event(&mut negative);
        let observed = observations(&negative);
        assert_eq!(
            observed[0].rpc_id.as_ref().unwrap().r#type,
            RpcIdType::Number
        );
        assert_eq!(observed[0].rpc_id.as_ref().unwrap().value, "-7");
        assert_eq!(observed[0].tool_names, vec!["shell"]);

        let mut unsigned_max = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "id": u64::MAX, "method": "tools/list"}),
        );
        annotate_event(&mut unsigned_max);
        let observed = observations(&unsigned_max);
        assert_eq!(
            observed[0].rpc_id.as_ref().unwrap().r#type,
            RpcIdType::Number
        );
        assert_eq!(
            observed[0].rpc_id.as_ref().unwrap().value,
            u64::MAX.to_string()
        );

        let mut string_negative = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "id": "-7", "method": "tools/call", "params": {"name": "shell"}}),
        );
        annotate_event(&mut string_negative);
        let observed = observations(&string_negative);
        assert_eq!(
            observed[0].rpc_id.as_ref().unwrap().r#type,
            RpcIdType::String
        );
        assert_eq!(observed[0].rpc_id.as_ref().unwrap().value, "-7");

        let mut fractional = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "id": 1.5, "method": "tools/list"}),
        );
        annotate_event(&mut fractional);
        assert!(observations(&fractional).is_empty());
        assert_eq!(
            fractional.data["call_observation_diagnostic"],
            json!("invalid")
        );
    }

    #[tokio::test]
    async fn analyzer_trait_annotates_fragmented_stdio_once_and_preserves_payload() {
        let request = r#"{"jsonrpc":"2.0","id":-7,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"/tmp/secret","token":"sk-secret"}}}"#;
        let split = 31;
        let first = stdio_event(1_000, "WRITE", 0, Some("pipe:[1]"), Some(&request[..split]));
        let second = stdio_event(
            1_001,
            "WRITE",
            0,
            Some("pipe:[1]"),
            Some(&format!("{}\n", &request[split..])),
        );
        let first_payload = first.data["data"].clone();
        let second_payload = second.data["data"].clone();

        let mut analyzer = CallObservationAnalyzer::new();
        assert_eq!(analyzer.name(), "call_observation");
        let output: Vec<Event> = analyzer
            .process(Box::pin(futures::stream::iter(vec![first, second])))
            .await
            .expect("CallObservationAnalyzer must accept the stream")
            .collect()
            .await;

        assert_eq!(output.len(), 2);
        assert_eq!(output[0].source, "stdio");
        assert_eq!(output[1].source, "stdio");
        assert_eq!(output[0].data["data"], first_payload);
        assert_eq!(output[1].data["data"], second_payload);
        assert!(observations(&output[0]).is_empty());
        let observed = observations(&output[1]);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].kind, CallKind::McpRequest);
        assert_eq!(observed[0].rpc_id.as_ref().unwrap().value, "-7");
        assert_eq!(observed[0].tool_names, vec!["read_file"]);
        let annotation = serde_json::to_string(&output[1].data["call_observations"]).unwrap();
        assert!(!annotation.contains("sk-secret"));
        assert!(!annotation.contains("/tmp/secret"));
    }

    #[test]
    fn stdio_jsonl_fragmentation_multiple_frames_and_direction_isolation() {
        let mut framer = mcp::StdioFramer::new();
        let mut issues = Issues::default();
        let request = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let first = stdio_event(1_000, "WRITE", 0, Some("pipe:[1]"), Some(&request[..20]));
        framer.observe(&first, &mut Vec::new(), &mut issues);
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Incomplete));

        let second = stdio_event(
            1_001,
            "WRITE",
            0,
            Some("pipe:[1]"),
            Some(&format!("{}\n", &request[20..])),
        );
        let mut second_observations = Vec::new();
        framer.observe(&second, &mut second_observations, &mut issues);
        assert_eq!(second_observations.len(), 1);
        assert_eq!(second_observations[0].kind, CallKind::McpRequest);

        let response_line = stdio_event(
            1_002,
            "READ",
            1,
            Some("pipe:[2]"),
            Some("{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"result\":{}}\n"),
        );
        let mut read_observations = Vec::new();
        framer.observe(&response_line, &mut read_observations, &mut issues);
        assert_eq!(read_observations.len(), 1);
        assert_eq!(
            read_observations[0].rpc_id.as_ref().unwrap().r#type,
            RpcIdType::String
        );

        let multi = stdio_event(
            1_003,
            "WRITE",
            0,
            Some("pipe:[1]"),
            Some(
                "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"a\"}\n{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"b\"}\n",
            ),
        );
        let mut multi_observations = Vec::new();
        framer.observe(&multi, &mut multi_observations, &mut issues);
        assert_eq!(multi_observations.len(), 2);
        assert_eq!(multi_observations[1].rpc_id.as_ref().unwrap().value, "3");
    }

    #[test]
    fn stdio_content_length_fragments_body_and_features() {
        let mut framer = mcp::StdioFramer::new();
        let mut issues = Issues::default();
        let body = r#"{"jsonrpc":"2.0","id":"req-1","result":{"ok":true}}"#;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let split = 12;
        let first = stdio_event(1_000, "READ", 1, None, Some(&header[..split]));
        let mut first_observations = Vec::new();
        framer.observe(&first, &mut first_observations, &mut issues);
        assert!(first_observations.is_empty());

        let payload = format!("{}{}", &header[split..], body);
        let second = stdio_event(1_001, "READ", 1, None, Some(&payload[..20]));
        framer.observe(&second, &mut Vec::new(), &mut issues);
        let third = stdio_event(1_002, "READ", 1, None, Some(&payload[20..]));
        let mut third_observations = Vec::new();
        framer.observe(&third, &mut third_observations, &mut issues);
        assert_eq!(third_observations.len(), 1);
        assert_eq!(third_observations[0].kind, CallKind::McpResponse);
        assert_eq!(third_observations[0].status, CallStatus::Completed);
        assert_eq!(
            third_observations[0].rpc_id.as_ref().unwrap().value,
            "req-1"
        );
    }

    #[test]
    fn truncated_copy_failed_and_lifecycle_clear_residue() {
        let mut framer = mcp::StdioFramer::new();
        let mut issues = Issues::default();
        let request = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let partial = stdio_event(1_000, "WRITE", 0, None, Some(&request[..20]));
        framer.observe(&partial, &mut Vec::new(), &mut issues);

        let mut copy_failed = stdio_event(1_001, "WRITE", 0, None, None);
        copy_failed.data["copy_failed"] = json!(true);
        copy_failed.data["len"] = json!(40);
        framer.observe(&copy_failed, &mut Vec::new(), &mut issues);
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Incomplete));

        let remainder = stdio_event(
            1_002,
            "WRITE",
            0,
            None,
            Some(&format!("{}\n", &request[20..])),
        );
        let mut remainder_observations = Vec::new();
        framer.observe(&remainder, &mut remainder_observations, &mut issues);
        assert!(
            remainder_observations.is_empty(),
            "truncated residue must not splice into the next frame"
        );

        let partial_again = stdio_event(1_003, "WRITE", 0, None, Some(&request[..20]));
        framer.observe(&partial_again, &mut Vec::new(), &mut issues);
        let lifecycle = stdio_event(1_004, "EXIT", 0, None, None);
        framer.observe(&lifecycle, &mut Vec::new(), &mut issues);
        let after_exit = stdio_event(
            1_005,
            "WRITE",
            0,
            None,
            Some(&format!("{}\n", &request[20..])),
        );
        let mut after_exit_observations = Vec::new();
        framer.observe(&after_exit, &mut after_exit_observations, &mut issues);
        assert!(after_exit_observations.is_empty());
    }

    #[test]
    fn malformed_line_is_diagnosed_without_poisoning_the_next_line() {
        let mut framer = mcp::StdioFramer::new();
        let mut issues = Issues::default();
        let event = stdio_event(
            1_000,
            "WRITE",
            0,
            None,
            Some("{not json\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n"),
        );
        let mut observed = Vec::new();
        framer.observe(&event, &mut observed, &mut issues);
        assert_eq!(observed.len(), 1);
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Invalid));
    }

    #[test]
    fn redacted_complete_frame_is_observed_without_arguments() {
        let mut framer = mcp::StdioFramer::new();
        let mut issues = Issues::default();
        let mut event = stdio_event(
            1_000,
            "WRITE",
            0,
            None,
            Some(
                "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"read_file\",\"arguments\":{\"token\":\"[REDACTED]\"}}}\n",
            ),
        );
        event.data["redaction"] = json!({"kind": "credential_shape"});
        let mut observed = Vec::new();
        framer.observe(&event, &mut observed, &mut issues);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].kind, CallKind::McpRequest);
        assert_eq!(observed[0].tool_names, vec!["read_file"]);
        let annotation = serde_json::to_string(&observed[0]).unwrap();
        assert!(!annotation.contains("[REDACTED]"));
        assert!(!annotation.contains("\"token\""));
        assert_eq!(
            observed[0].arguments_digest, None,
            "a redacted invocation has no honest argument digest"
        );
    }

    #[test]
    fn limits_are_diagnosed_and_capacity_is_bounded() {
        let mut issues = Issues::default();
        let mut framer = mcp::StdioFramer::new();
        let big = stdio_event(
            1_000,
            "WRITE",
            0,
            None,
            Some(&"x".repeat(mcp::MAX_STDIO_FRAME_BYTES + 1)),
        );
        framer.observe(&big, &mut Vec::new(), &mut issues);
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Limit));

        let mut issues = Issues::default();
        let mut framer = mcp::StdioFramer::new();
        for fd in 0..mcp::MAX_STREAMS as i64 {
            let event = stdio_event(fd as u64, "WRITE", fd, None, Some("{"));
            framer.observe(&event, &mut Vec::new(), &mut issues);
        }
        let overflow = stdio_event(100, "WRITE", mcp::MAX_STREAMS as i64, None, Some("{"));
        framer.observe(&overflow, &mut Vec::new(), &mut issues);
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Limit));

        let mut many = String::new();
        for id in 0..130 {
            many.push_str(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"m\"}}\n"
            ));
        }
        let mut event = stdio_event(1_000, "WRITE", 9, None, Some(&many));
        annotate_event(&mut event);
        assert_eq!(
            observations(&event).len(),
            MAX_OBSERVATIONS_PER_EVENT,
            "the analyzer, not the framer, owns the per-event annotation cap"
        );
        assert_eq!(event.data["call_observation_diagnostic"], json!("limit"));
    }

    #[test]
    fn mcp_sse_frames_are_separate_protocol_messages_without_bodies() {
        let mut event = sse_event(vec![
            json!({"event": "message", "data": "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"content\":[]}}"}),
            json!({"event": "message", "data": "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"token\":\"sk-secret\"}}"}),
        ]);
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed.len(), 2);
        assert_eq!(observed[0].kind, CallKind::McpResponse);
        assert_eq!(observed[0].status, CallStatus::Completed);
        assert!(observed[0].streaming);
        assert_eq!(observed[1].kind, CallKind::McpNotification);
        assert_eq!(observed[1].status, CallStatus::Observed);
        assert_eq!(
            observed[1].operation.as_deref(),
            Some("notifications/progress")
        );
        assert!(!format!("{:?}", event.data["call_observations"]).contains("sk-secret"));
    }

    #[test]
    fn stdio_timeout_total_capacity_and_identity_boundaries_are_diagnosed() {
        let mut framer = mcp::StdioFramer::new();
        let mut issues = Issues::default();
        let partial = stdio_event(1_000, "WRITE", 0, None, Some("{"));
        framer.observe(&partial, &mut Vec::new(), &mut issues);
        let late = stdio_event(
            1_000 + 60_000_000_001,
            "WRITE",
            0,
            None,
            Some("\"jsonrpc\":\"2.0\"}\n"),
        );
        framer.observe(&late, &mut Vec::new(), &mut issues);
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Incomplete));

        let mut issues = Issues::default();
        let mut framer = mcp::StdioFramer::new();
        let partial = format!("{{{}", "x".repeat(250 * 1024));
        for fd in 0..17 {
            let event = stdio_event(fd as u64, "WRITE", fd, None, Some(&partial));
            framer.observe(&event, &mut Vec::new(), &mut issues);
        }
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Limit));

        let mut issues = Issues::default();
        let mut framer = mcp::StdioFramer::new();
        let request = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let one_pid = stdio_event(1_000, "WRITE", 0, None, Some(&request[..20]));
        framer.observe(&one_pid, &mut Vec::new(), &mut issues);
        let other_pid = Event::new_with_timestamp(
            1_001,
            "stdio".to_string(),
            6000,
            "other-server".to_string(),
            json!({
                "direction": "WRITE",
                "timestamp_ns": 1_001,
                "pid": 6000,
                "fd": 0,
                "fd_target": null,
                "copy_failed": false,
                "truncated": false,
                "data": format!("{}\n", &request[20..]),
            }),
        );
        let mut observed = Vec::new();
        framer.observe(&other_pid, &mut observed, &mut issues);
        assert!(observed.is_empty(), "streams never pair across processes");
    }

    #[test]
    fn error_response_inherits_the_request_path_for_provider_attribution() {
        let mut request = http_request("/v1/messages", json!({"messages": []}));
        request.data["captured_tls"] = json!({"pid": 42, "ssl_ptr": 987654});
        let mut response = http_response(
            401,
            "",
            json!({"type": "error", "error": {"type": "authentication_error"}}),
        );
        response.data["captured_tls"] = json!({"pid": 42, "ssl_ptr": 987654});
        response.timestamp = 2_000;

        annotate_pair(&mut request, &mut response);
        let observed = observations(&response);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].protocol, CallProtocol::Anthropic);
        assert_eq!(observed[0].status, CallStatus::Error);
        assert!(!observed[0].streaming);
    }

    #[test]
    fn an_unpaired_error_response_stays_unknown_rather_than_guessing_a_provider() {
        let mut response = http_response(
            401,
            "",
            json!({"type": "error", "error": {"type": "authentication_error"}}),
        );
        response.data["captured_tls"] = json!({"pid": 42, "ssl_ptr": 111});
        annotate_event(&mut response);
        assert!(
            observations(&response).is_empty(),
            "a response without an observed request path has no provider evidence"
        );
    }

    #[test]
    fn gemini_multi_candidate_response_requires_every_candidate_to_finish() {
        let mut event = http_response(
            200,
            "/v1beta/models/gemini-synthetic:generateContent",
            json!({
                "responseId": "gemini-multi",
                "candidates": [
                    {"index": 0, "finishReason": "STOP", "content": {"parts": []}},
                    {"index": 1, "content": {"parts": [{"functionCall": {"name": "search", "args": {}}}]}}
                ]
            }),
        );
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed.len(), 1);
        assert_eq!(
            observed[0].status,
            CallStatus::Incomplete,
            "an unfinished candidate must not be reported as a completed generation"
        );
        assert_eq!(observed[0].tool_names, vec!["search"]);
        assert_eq!(observed[0].finish_reasons, vec!["stop"]);
    }

    #[test]
    fn gemini_streamed_tool_call_failure_is_an_error_not_a_success() {
        let failed = json!({
            "candidates": [{
                "index": 0,
                "finishReason": "MALFORMED_FUNCTION_CALL",
                "content": {"parts": []}
            }],
            "responseId": "gemini-error-stream"
        });
        let mut event = sse_event(vec![json!({
            "event": null,
            "data": failed.to_string(),
            "parsed_data": failed
        })]);
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed.len(), 1);
        assert_eq!(
            observed[0].status,
            CallStatus::Error,
            "a provider tool-call failure must not be reported as a completed generation"
        );
        assert_eq!(
            observed[0].finish_reasons,
            vec!["malformed_function_call"],
            "the failure reason stays visible"
        );
    }

    #[test]
    fn gemini_streamed_candidates_each_keep_their_own_completion() {
        let first = json!({
            "candidates": [
                {"index": 0, "content": {"parts": [{"functionCall": {"name": "tool_a", "args": {}}}]}}
            ],
            "responseId": "gemini-stream-multi"
        });
        let second = json!({
            "candidates": [
                {"index": 0, "content": {"parts": []}, "finishReason": "STOP"}
            ],
            "responseId": "gemini-stream-multi"
        });
        let third = json!({
            "candidates": [
                {"index": 1, "content": {"parts": [{"text": "still streaming"}]}}
            ],
            "responseId": "gemini-stream-multi"
        });
        let mut event = sse_event(vec![
            json!({"event": null, "data": first.to_string(), "parsed_data": first}),
            json!({"event": null, "data": second.to_string(), "parsed_data": second}),
            json!({"event": null, "data": third.to_string(), "parsed_data": third}),
        ]);
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed.len(), 1);
        assert_eq!(
            observed[0].status,
            CallStatus::Incomplete,
            "candidate 1 has not finished, so the stream is not complete"
        );
        assert_eq!(observed[0].finish_reasons, vec!["stop"]);
    }

    #[test]
    fn stdio_content_length_header_case_whitespace_and_mixed_framing() {
        let mut framer = mcp::StdioFramer::new();
        let mut issues = Issues::default();
        let response = r#"{"jsonrpc":"2.0","id":"req-1","result":{}}"#;
        // Lowercase field name, padding before the colon and around the value,
        // followed by a JSONL frame on the same direction/stream.
        let wire = format!("content-length :  {}\r\n\r\n{}\n", response.len(), response);
        let mut observed = Vec::new();
        framer.observe(
            &stdio_event(1_000, "READ", 3, None, Some(&wire)),
            &mut observed,
            &mut issues,
        );
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].kind, CallKind::McpResponse);
        assert_eq!(
            observed[0].rpc_id.as_ref().unwrap().r#type,
            RpcIdType::String
        );
        assert_eq!(observed[0].rpc_id.as_ref().unwrap().value, "req-1");
        assert!(issues.diagnostic().is_none());

        // A notification has no id and must not become a request/response.
        let notification =
            r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{"token":"sk-secret"}}"#;
        let frame = format!(
            "Content-Length: {}\r\n\r\n{}",
            notification.len(),
            notification
        );
        let mut observed = Vec::new();
        framer.observe(
            &stdio_event(1_001, "READ", 3, None, Some(&frame)),
            &mut observed,
            &mut issues,
        );
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].kind, CallKind::McpNotification);
        assert_eq!(observed[0].rpc_id, None);
        assert!(
            !serde_json::to_string(&observed[0])
                .unwrap()
                .contains("sk-secret")
        );
    }

    #[test]
    fn stdio_content_length_frame_survives_every_split_point() {
        let body = r#"{"jsonrpc":"2.0","id":"req-7","result":{}}"#;
        let wire = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
        for split in 1..wire.len() {
            let mut framer = mcp::StdioFramer::new();
            let mut issues = Issues::default();
            let mut observed = Vec::new();
            framer.observe(
                &stdio_event(1, "READ", 5, None, Some(&wire[..split])),
                &mut observed,
                &mut issues,
            );
            framer.observe(
                &stdio_event(2, "READ", 5, None, Some(&wire[split..])),
                &mut observed,
                &mut issues,
            );
            assert_eq!(observed.len(), 1, "split at byte {split}: {wire:?}");
            assert_eq!(observed[0].rpc_id.as_ref().unwrap().value, "req-7");
        }
    }

    #[test]
    fn stdio_content_length_negative_oversized_and_truncated_are_diagnosed() {
        // Negative length: unparseable framing, no fabricated message.
        let mut issues = Issues::default();
        let mut framer = mcp::StdioFramer::new();
        let mut observed = Vec::new();
        framer.observe(
            &stdio_event(1, "READ", 4, None, Some("Content-Length: -5\r\n\r\n{}")),
            &mut observed,
            &mut issues,
        );
        assert!(observed.is_empty());
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Invalid));

        // Declared length beyond the per-frame cap: a limit, not an attempt.
        let mut issues = Issues::default();
        let mut framer = mcp::StdioFramer::new();
        let oversized = format!("Content-Length: {}\r\n\r\n", mcp::MAX_STDIO_FRAME_BYTES + 1);
        let mut observed = Vec::new();
        framer.observe(
            &stdio_event(1, "READ", 4, None, Some(&oversized)),
            &mut observed,
            &mut issues,
        );
        assert!(observed.is_empty());
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Limit));

        // Truncated body: still incomplete, never dispatched.
        let mut issues = Issues::default();
        let mut framer = mcp::StdioFramer::new();
        let body = r#"{"jsonrpc":"2.0","id":9,"result":{}}"#;
        let truncated = format!("Content-Length: {}\r\n\r\n{}", body.len(), &body[..10]);
        let mut observed = Vec::new();
        framer.observe(
            &stdio_event(1, "READ", 4, None, Some(&truncated)),
            &mut observed,
            &mut issues,
        );
        assert!(observed.is_empty());
        assert_eq!(issues.diagnostic(), Some(Diagnostic::Incomplete));
    }

    #[test]
    fn provider_tool_calls_keep_provider_ids_indexes_and_argument_digests() {
        // Anthropic `tool_use` carries a stable tool_use id and an input object.
        let mut anthropic = http_response(
            200,
            "/v1/messages",
            json!({
                "id": "msg-tools",
                "type": "message",
                "model": "synthetic-model",
                "content": [
                    {"type": "text", "text": "ignored"},
                    {"type": "tool_use", "id": "toolu_1", "name": "Read", "input": {"path": "/x"}}
                ],
                "stop_reason": "tool_use",
                "usage": {"input_tokens": 3, "output_tokens": 1}
            }),
        );
        annotate_event(&mut anthropic);
        let observed = observations(&anthropic);
        assert_eq!(observed[0].tool_calls.len(), 1);
        assert_eq!(observed[0].tool_calls[0].id.as_deref(), Some("toolu_1"));
        assert_eq!(observed[0].tool_calls[0].name, "Read");
        assert_eq!(observed[0].tool_names, vec!["Read"]);
        let anthropic_digest = observed[0].tool_calls[0]
            .arguments_digest
            .clone()
            .expect("anthropic arguments digest");

        // OpenAI Chat exposes `tool_calls[].id` and a JSON-encoded arguments string.
        let mut chat = http_response(
            200,
            "/v1/chat/completions",
            json!({
                "id": "chatcmpl-tools",
                "model": "synthetic-model",
                "choices": [{
                    "finish_reason": "tool_calls",
                    "message": {"tool_calls": [{
                        "id": "call_2",
                        "function": {"name": "shell", "arguments": "{\"path\":\"/x\"}"}
                    }]}
                }],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1}
            }),
        );
        annotate_event(&mut chat);
        let observed = observations(&chat);
        assert_eq!(observed[0].tool_calls[0].id.as_deref(), Some("call_2"));
        assert_eq!(
            observed[0].tool_calls[0].arguments_digest.as_deref(),
            Some(anthropic_digest.as_str()),
            "canonical arguments digest is provider-independent"
        );

        // OpenAI Responses exposes `function_call.call_id`.
        let mut responses = http_response(
            200,
            "/v1/responses",
            json!({
                "id": "resp-tools",
                "model": "synthetic-model",
                "status": "completed",
                "output": [{
                    "type": "function_call",
                    "call_id": "call_3",
                    "name": "read_file",
                    "arguments": "{\"path\":\"/y\"}"
                }],
                "usage": {"input_tokens": 1, "output_tokens": 1}
            }),
        );
        annotate_event(&mut responses);
        let observed = observations(&responses);
        assert_eq!(observed[0].tool_calls[0].id.as_deref(), Some("call_3"));

        // Gemini `functionCall` has no call id: None is the honest value.
        let mut gemini = http_response(
            200,
            "/v1beta/models/x:generateContent",
            json!({
                "responseId": "gemini-tools",
                "modelVersion": "synthetic-model",
                "candidates": [{
                    "index": 0,
                    "content": {"parts": [{"functionCall": {"name": "tool_d", "args": {"q": 1}}}]},
                    "finishReason": "STOP"
                }],
                "usageMetadata": {"promptTokenCount": 1, "candidatesTokenCount": 1}
            }),
        );
        annotate_event(&mut gemini);
        let observed = observations(&gemini);
        assert_eq!(observed[0].tool_calls[0].id, None);
        assert_eq!(observed[0].tool_calls[0].name, "tool_d");
        assert!(observed[0].tool_calls[0].arguments_digest.is_some());
    }

    #[test]
    fn streaming_chat_tool_fragments_keep_the_id_and_digest() {
        let mut event = sse_event(vec![
            frame(
                "",
                json!({"id": "chatcmpl-frag", "choices": [{"index": 0, "delta": {"tool_calls": [
                    {"index": 0, "id": "call_frag", "function": {"name": "shell", "arguments": "{\"path\":"}}
                ]}}]}),
            ),
            frame(
                "",
                json!({"id": "chatcmpl-frag", "choices": [{"index": 0, "delta": {"tool_calls": [
                    {"index": 0, "function": {"arguments": "\"/x\"}"}}
                ]}, "finish_reason": "tool_calls"}]}),
            ),
        ]);
        annotate_event(&mut event);
        let observed = observations(&event);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].tool_calls.len(), 1);
        assert_eq!(observed[0].tool_calls[0].id.as_deref(), Some("call_frag"));
        assert_eq!(observed[0].tool_calls[0].name, "shell");
        assert!(
            observed[0].tool_calls[0].arguments_digest.is_some(),
            "fragmented arguments are reassembled before digesting"
        );
    }

    #[test]
    fn mcp_tools_call_records_the_canonical_dispatch_digest() {
        let mut request = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
                   "params": {"name": "Bash", "arguments": {"command": "ls -la"}}}),
        );
        annotate_event(&mut request);
        let observed = observations(&request);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].kind, CallKind::McpRequest);
        assert_eq!(observed[0].tool_names, vec!["Bash"]);
        assert!(
            observed[0].arguments_digest.is_some(),
            "a tools/call dispatch must carry the argument digest"
        );

        // A non-tools/call request is not a tool dispatch and needs no digest.
        let mut ping = http_request(
            "/mcp",
            json!({"jsonrpc": "2.0", "id": 8, "method": "tools/list"}),
        );
        annotate_event(&mut ping);
        let observed = observations(&ping);
        assert_eq!(observed[0].arguments_digest, None);
    }

    #[test]
    fn analyzer_caps_observations_per_event() {
        let mut event = Event::new_with_timestamp(
            1_000,
            "sse_processor".to_string(),
            1,
            "agent".to_string(),
            json!({"sse_events": []}),
        );
        event.data["call_observations"] = json!(
            (0..MAX_OBSERVATIONS_PER_EVENT)
                .map(|id| {
                    json!({
                        "schema": CALL_OBSERVATION_SCHEMA,
                        "protocol": "mcp",
                        "kind": "mcp_request",
                        "status": "observed",
                        "model": null,
                        "operation": "m",
                        "response_id": null,
                        "rpc_id": {"type": "number", "value": id.to_string()},
                        "input_tokens": null,
                        "output_tokens": null,
                        "cache_creation_input_tokens": null,
                        "cache_read_input_tokens": null,
                        "tool_names": [],
                        "finish_reasons": [],
                        "streaming": false,
                        "latency_ns": null,
                        "ttft_ns": null
                    })
                })
                .collect::<Vec<_>>()
        );
        let mut more = sse_event(vec![frame(
            "message",
            json!({"jsonrpc": "2.0", "id": 129, "method": "m"}),
        )]);
        more.data["call_observations"] = event.data["call_observations"].clone();
        annotate_event(&mut more);
        assert_eq!(observations(&more).len(), MAX_OBSERVATIONS_PER_EVENT);
        assert_eq!(more.data["call_observation_diagnostic"], json!("limit"));
    }
}
