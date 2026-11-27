// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Pure provider-metadata parsing for Anthropic, OpenAI Chat/Responses and
//! Gemini responses.
//!
//! Only normalized `http_parser` responses and `sse_processor` frames reach
//! this module. Request bodies are never scanned for calls or tool
//! declarations. Provider selection is structural; paths only disambiguate an
//! error body that has no successful response shape.

use super::mcp::MAX_PARSE_BYTES;
use super::types::{
    CallKind, CallObservation, CallProtocol, CallStatus, GeminiCandidates, Issues, ToolCall,
    arguments_digest, arguments_digest_from_value, count, optional_string, push_unique,
    update_count,
};
use crate::framework::core::Event;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provider {
    Anthropic,
    Chat,
    Responses,
    Gemini,
}

impl Provider {
    fn protocol(self) -> CallProtocol {
        match self {
            Self::Anthropic => CallProtocol::Anthropic,
            Self::Chat => CallProtocol::OpenAiChat,
            Self::Responses => CallProtocol::OpenAiResponses,
            Self::Gemini => CallProtocol::Gemini,
        }
    }
}

pub(crate) fn from_http_event(
    event: &Event,
    out: &mut Vec<CallObservation>,
    issues: &mut Issues,
    request_path: Option<&str>,
) -> bool {
    let data = &event.data;
    if data.get("message_type").and_then(Value::as_str) != Some("response") {
        return false;
    }
    let path = data
        .get("path")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .or(request_path);
    let Some(body) = data.get("body").and_then(Value::as_str) else {
        return false;
    };
    if body.len() > MAX_PARSE_BYTES {
        if is_llm_path(path) {
            issues.limit = true;
            return true;
        }
        return false;
    }
    let parsed: Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(_) => {
            if is_llm_path(path) {
                issues.invalid = true;
                return true;
            }
            return false;
        }
    };
    if parsed.get("jsonrpc").and_then(Value::as_str) == Some("2.0") {
        // JSON-RPC belongs to the MCP parser even when its error body happens
        // to share an LLM-looking path.
        return false;
    }
    let Some(provider) = detect(&parsed, path) else {
        return false;
    };

    let status_code = data.get("status_code").and_then(Value::as_u64);
    let errored = status_code.is_some_and(|code| code >= 400) || is_error_body(&parsed);
    let observation = if errored {
        Some(error_observation(provider))
    } else {
        parse_non_streaming(provider, &parsed, issues)
    };
    match observation {
        Some(observation) => {
            out.push(observation);
            true
        }
        None => {
            issues.incomplete = true;
            true
        }
    }
}

pub(crate) fn from_sse_event(
    event: &Event,
    out: &mut Vec<CallObservation>,
    issues: &mut Issues,
) -> bool {
    let Some(frames) = event.data.get("sse_events").and_then(Value::as_array) else {
        return false;
    };
    if frames.is_empty() {
        return false;
    }

    let mut parsed_frames: Vec<(Option<&str>, Option<Value>, Option<&str>)> =
        Vec::with_capacity(frames.len());
    for frame in frames {
        let event_name = frame.get("event").and_then(Value::as_str);
        let data = frame.get("data").and_then(Value::as_str);
        if data.is_some_and(|text| text.len() > MAX_PARSE_BYTES) {
            issues.limit = true;
            continue;
        }
        let parsed = match frame.get("parsed_data") {
            Some(value) if !value.is_null() => Some(value.clone()),
            _ => match data {
                Some(text) => serde_json::from_str(text).ok(),
                None => None,
            },
        };
        parsed_frames.push((event_name, parsed, data));
    }

    // MCP over SSE carries JSON-RPC frames; the MCP parser owns those.
    if parsed_frames.iter().any(|(_, parsed, _)| {
        parsed
            .as_ref()
            .is_some_and(|value| value.get("jsonrpc").and_then(Value::as_str) == Some("2.0"))
    }) {
        return false;
    }

    let provider = detect_sse(&parsed_frames);
    let Some(provider) = provider else {
        return false;
    };

    let mut state = SseState::new(provider);
    state.reasoning_chars = event.data.get("reasoning_chars").and_then(Value::as_u64);
    for (event_name, parsed, data) in &parsed_frames {
        if data.is_some_and(|data| data.trim() == "[DONE]") {
            state.terminal = true;
            continue;
        }
        let Some(parsed) = parsed else {
            continue;
        };
        state.consume(event_name.as_deref(), parsed, issues);
    }

    if !state.has_signal() {
        return false;
    }
    out.push(state.finish());
    true
}

#[derive(Debug)]
struct SseState {
    provider: Provider,
    model: Option<String>,
    response_id: Option<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    tool_names: Vec<String>,
    tool_calls: Vec<ToolCall>,
    /// Additive provider tool-argument fragments keyed by the provider's tool
    /// block index; reassembled at finish so a streaming call still gets a
    /// canonical arguments digest.
    tool_arguments: std::collections::BTreeMap<u64, String>,
    finish_reasons: Vec<String>,
    reasoning_chars: Option<u64>,
    reasoning_tokens: Option<u64>,
    /// Gemini candidates finish independently; completion needs all of them.
    gemini: GeminiCandidates,
    terminal: bool,
    incomplete: bool,
    error: bool,
    saw_signal: bool,
}

impl SseState {
    fn new(provider: Provider) -> Self {
        Self {
            provider,
            model: None,
            response_id: None,
            input_tokens: None,
            output_tokens: None,
            cache_creation_input_tokens: None,
            cache_read_input_tokens: None,
            tool_names: Vec::new(),
            tool_calls: Vec::new(),
            tool_arguments: std::collections::BTreeMap::new(),
            finish_reasons: Vec::new(),
            reasoning_chars: None,
            reasoning_tokens: None,
            gemini: GeminiCandidates::default(),
            terminal: false,
            incomplete: false,
            error: false,
            saw_signal: false,
        }
    }

    fn has_signal(&self) -> bool {
        self.saw_signal
            || self.model.is_some()
            || self.response_id.is_some()
            || self.input_tokens.is_some()
            || self.output_tokens.is_some()
            || !self.tool_names.is_empty()
            || !self.finish_reasons.is_empty()
    }

    fn set_model(&mut self, value: Option<&Value>, issues: &mut Issues) {
        if self.model.is_none()
            && let Some(model) = optional_string(value, issues)
        {
            self.model = Some(model.to_string());
            self.saw_signal = true;
        }
    }

    fn set_response_id(&mut self, value: Option<&Value>, issues: &mut Issues) {
        if self.response_id.is_none()
            && let Some(id) = optional_string(value, issues)
        {
            self.response_id = Some(id.to_string());
            self.saw_signal = true;
        }
    }

    fn update_usage(
        &mut self,
        usage: Option<&Value>,
        input: &str,
        output: &str,
        cache_creation: Option<&str>,
        cache_read: Option<&str>,
        issues: &mut Issues,
    ) {
        let Some(usage) = usage.filter(|value| value.is_object()) else {
            return;
        };
        let before = self.input_tokens.is_some() || self.output_tokens.is_some();
        update_count(&mut self.input_tokens, usage.get(input), issues);
        update_count(&mut self.output_tokens, usage.get(output), issues);
        if let Some(key) = cache_creation {
            update_count(
                &mut self.cache_creation_input_tokens,
                usage.get(key),
                issues,
            );
        }
        if let Some(key) = cache_read {
            update_count(&mut self.cache_read_input_tokens, usage.get(key), issues);
        }
        if !before && (self.input_tokens.is_some() || self.output_tokens.is_some()) {
            self.saw_signal = true;
        }
    }

    fn add_tool(&mut self, value: Option<&Value>, issues: &mut Issues) {
        if let Some(name) = optional_string(value, issues) {
            push_unique(&mut self.tool_names, name);
            self.saw_signal = true;
        }
    }

    /// Upsert a provider proposal keyed by its provider block index. Name and
    /// id arrive once; later fragments only fill what is still missing.
    fn upsert_tool(&mut self, index: Option<u64>, id: Option<&str>, name: Option<&str>) {
        if let Some(existing) = index.and_then(|index| {
            self.tool_calls
                .iter_mut()
                .find(|call| call.index == Some(index))
        }) {
            if existing.id.is_none() {
                existing.id = id.map(str::to_string);
            }
            if existing.name.is_empty()
                && let Some(name) = name
            {
                existing.name = name.to_string();
            }
            return;
        }
        if let Some(name) = name {
            self.tool_calls.push(ToolCall::new(
                id.map(str::to_string),
                name.to_string(),
                index,
            ));
            self.saw_signal = true;
        }
    }

    fn push_tool_argument(&mut self, index: Option<u64>, fragment: &str) {
        if let Some(index) = index {
            self.tool_arguments
                .entry(index)
                .or_default()
                .push_str(fragment);
        }
    }

    /// Reassemble fragmented JSON and attach canonical digests. A fragment set
    /// that does not parse stays `None`; a digest of junk would be a false
    /// witness for proposal→dispatch linking.
    fn finalize_tool_digests(&mut self) {
        for call in &mut self.tool_calls {
            if call.arguments_digest.is_some() {
                continue;
            }
            let Some(index) = call.index else {
                continue;
            };
            let Some(fragment) = self.tool_arguments.get(&index) else {
                continue;
            };
            let Ok(parsed) = serde_json::from_str::<Value>(fragment) else {
                continue;
            };
            call.arguments_digest = arguments_digest(Some(&parsed));
        }
    }

    fn add_finish(&mut self, value: Option<&Value>, issues: &mut Issues) {
        if let Some(reason) = optional_string(value, issues) {
            let reason = reason.to_ascii_lowercase();
            push_unique(&mut self.finish_reasons, &reason);
            self.terminal = true;
            self.saw_signal = true;
        }
    }

    fn consume(&mut self, event_name: Option<&str>, value: &Value, issues: &mut Issues) {
        match self.provider {
            Provider::Anthropic => self.consume_anthropic(event_name, value, issues),
            Provider::Chat => self.consume_chat(event_name, value, issues),
            Provider::Responses => self.consume_responses(event_name, value, issues),
            Provider::Gemini => self.consume_gemini(event_name, value, issues),
        }
    }

    fn consume_anthropic(&mut self, event_name: Option<&str>, value: &Value, issues: &mut Issues) {
        let kind = event_name
            .filter(|name| !name.is_empty())
            .or_else(|| value.get("type").and_then(Value::as_str));
        match kind {
            Some("message_start") => {
                if let Some(message) = value.get("message") {
                    self.set_response_id(message.get("id"), issues);
                    self.set_model(message.get("model"), issues);
                    self.update_usage(
                        message.get("usage"),
                        "input_tokens",
                        "output_tokens",
                        Some("cache_creation_input_tokens"),
                        Some("cache_read_input_tokens"),
                        issues,
                    );
                    collect_anthropic_tools(
                        message.get("content"),
                        &mut self.tool_names,
                        &mut self.tool_calls,
                    );
                }
            }
            Some("content_block_start") => {
                let block = value.get("content_block");
                if block
                    .and_then(|block| block.get("type"))
                    .and_then(Value::as_str)
                    == Some("tool_use")
                {
                    self.add_tool(block.and_then(|block| block.get("name")), issues);
                    let tool_id = block
                        .and_then(|block| block.get("id"))
                        .and_then(Value::as_str);
                    let name = block
                        .and_then(|block| block.get("name"))
                        .and_then(Value::as_str);
                    let index = value.get("index").and_then(Value::as_u64);
                    self.upsert_tool(index, tool_id, name);
                    if let Some(digest) = block
                        .and_then(|block| block.get("input"))
                        .and_then(|input| arguments_digest(Some(input)))
                        && let Some(call) = index.and_then(|index| {
                            self.tool_calls
                                .iter_mut()
                                .find(|call| call.index == Some(index))
                        })
                    {
                        call.arguments_digest = Some(digest);
                    }
                }
            }
            Some("content_block_delta") => {
                if let Some(delta) = value.get("delta")
                    && delta.get("type").and_then(Value::as_str) == Some("input_json_delta")
                {
                    let index = value.get("index").and_then(Value::as_u64);
                    if let Some(fragment) = delta.get("partial_json").and_then(Value::as_str) {
                        self.push_tool_argument(index, fragment);
                    }
                }
            }
            Some("message_delta") => {
                if let Some(delta) = value.get("delta") {
                    if delta.get("stop_reason").is_some_and(Value::is_null) {
                        self.incomplete = true;
                    }
                    self.add_finish(delta.get("stop_reason"), issues);
                }
                self.update_usage(
                    value.get("usage"),
                    "input_tokens",
                    "output_tokens",
                    Some("cache_creation_input_tokens"),
                    Some("cache_read_input_tokens"),
                    issues,
                );
            }
            Some("message_stop") => {
                self.terminal = true;
                self.saw_signal = true;
            }
            Some("error") => {
                self.error = true;
                self.saw_signal = true;
            }
            _ => {
                if value.get("type").and_then(Value::as_str) == Some("error") {
                    self.error = true;
                    self.saw_signal = true;
                }
            }
        }
        if value.get("error").is_some() {
            self.error = true;
            self.saw_signal = true;
        }
    }

    fn consume_chat(&mut self, _event_name: Option<&str>, value: &Value, issues: &mut Issues) {
        self.set_response_id(value.get("id"), issues);
        self.set_model(value.get("model"), issues);
        if let Some(choices) = value.get("choices").and_then(Value::as_array) {
            for choice in choices {
                self.add_finish(choice.get("finish_reason"), issues);
                let message = choice.get("message").or_else(|| choice.get("delta"));
                if let Some(message) = message {
                    collect_chat_tools(
                        message,
                        &mut self.tool_names,
                        &mut self.tool_calls,
                        &mut self.tool_arguments,
                    );
                }
            }
        }
        self.update_usage(
            value.get("usage"),
            "prompt_tokens",
            "completion_tokens",
            Some("cache_creation_input_tokens"),
            Some("cache_read_input_tokens"),
            issues,
        );
        if let Some(usage) = value.get("usage") {
            update_count(
                &mut self.cache_read_input_tokens,
                usage
                    .get("prompt_tokens_details")
                    .and_then(|details| details.get("cached_tokens")),
                issues,
            );
            update_count(
                &mut self.reasoning_tokens,
                usage
                    .get("completion_tokens_details")
                    .and_then(|details| details.get("reasoning_tokens")),
                issues,
            );
        }
        if value.get("error").is_some() {
            self.error = true;
            self.saw_signal = true;
        }
    }

    fn consume_responses(&mut self, event_name: Option<&str>, value: &Value, issues: &mut Issues) {
        if event_name == Some("error") || value.get("type").and_then(Value::as_str) == Some("error")
        {
            self.error = true;
            self.terminal = true;
            self.saw_signal = true;
            return;
        }
        let response = value.get("response").unwrap_or(value);
        self.set_response_id(response.get("id"), issues);
        self.set_model(response.get("model"), issues);
        if let Some(status) = response.get("status").and_then(Value::as_str) {
            match status {
                "failed" | "cancelled" => {
                    self.error = true;
                    self.incomplete = false;
                }
                "incomplete" => self.incomplete = true,
                "in_progress" => {
                    if !self.terminal {
                        self.incomplete = true;
                    }
                }
                "completed" => {
                    self.incomplete = false;
                    self.terminal = true;
                }
                _ => {}
            }
            self.saw_signal = true;
        }
        if value.get("type").and_then(Value::as_str) == Some("response.failed") {
            self.error = true;
        }
        if value.get("type").and_then(Value::as_str) == Some("response.incomplete") {
            self.incomplete = true;
        }
        if value.get("type").and_then(Value::as_str) == Some("response.completed") {
            self.terminal = true;
            self.incomplete = false;
        }
        self.update_usage(
            response.get("usage").filter(|value| !value.is_null()),
            "input_tokens",
            "output_tokens",
            Some("cache_creation_input_tokens"),
            Some("cache_read_input_tokens"),
            issues,
        );
        if let Some(usage) = response.get("usage") {
            update_count(
                &mut self.reasoning_tokens,
                usage
                    .get("output_tokens_details")
                    .and_then(|details| details.get("reasoning_tokens")),
                issues,
            );
        }
        if let Some(usage) = response.get("usage") {
            update_count(
                &mut self.cache_read_input_tokens,
                usage
                    .get("input_tokens_details")
                    .and_then(|details| details.get("cached_tokens")),
                issues,
            );
        }
        collect_responses_tools(
            response.get("output"),
            &mut self.tool_names,
            &mut self.tool_calls,
        );
        collect_responses_tools(
            value.get("output"),
            &mut self.tool_names,
            &mut self.tool_calls,
        );
        if let Some(item) = value.get("item")
            && item.get("type").and_then(Value::as_str) == Some("function_call")
            && let Some(name) = item.get("name").and_then(Value::as_str)
        {
            push_unique(&mut self.tool_names, name);
            push_responses_call(item, &mut self.tool_calls);
        }
        if value.get("error").is_some() {
            self.error = true;
            self.saw_signal = true;
        }
    }

    fn consume_gemini(&mut self, _event_name: Option<&str>, value: &Value, issues: &mut Issues) {
        self.set_response_id(value.get("responseId"), issues);
        self.set_model(value.get("modelVersion"), issues);
        self.gemini.observe_chunk(value);
        if let Some(candidates) = value.get("candidates").and_then(Value::as_array) {
            for candidate in candidates {
                if let Some(reason) = candidate.get("finishReason").and_then(Value::as_str)
                    && !reason.is_empty()
                    && reason != "FINISH_REASON_UNSPECIFIED"
                {
                    self.add_finish(Some(&Value::String(reason.to_ascii_lowercase())), issues);
                }
                collect_gemini_tools(candidate, &mut self.tool_names, &mut self.tool_calls);
            }
        }
        if let Some(usage) = value.get("usageMetadata") {
            update_count(
                &mut self.input_tokens,
                usage.get("promptTokenCount"),
                issues,
            );
            update_count(
                &mut self.output_tokens,
                usage.get("candidatesTokenCount"),
                issues,
            );
            update_count(
                &mut self.cache_read_input_tokens,
                usage.get("cachedContentTokenCount"),
                issues,
            );
            update_count(
                &mut self.cache_creation_input_tokens,
                usage.get("cacheTokensCreated"),
                issues,
            );
            self.saw_signal = true;
        }
        if value.get("error").is_some() {
            self.error = true;
            self.saw_signal = true;
        }
    }

    fn finish(mut self) -> CallObservation {
        self.finalize_tool_digests();
        let status = if self.error {
            CallStatus::Error
        } else if self.provider == Provider::Gemini {
            // Candidates are independent: every observed candidate must have
            // finished before the response counts as completed. A provider
            // call failure outranks completion, matching the non-streaming path.
            if self.gemini.has_error() {
                CallStatus::Error
            } else if self.gemini.all_finished() {
                CallStatus::Completed
            } else {
                CallStatus::Incomplete
            }
        } else if self.incomplete || !self.terminal {
            CallStatus::Incomplete
        } else {
            CallStatus::Completed
        };
        let mut observation =
            CallObservation::new(self.provider.protocol(), CallKind::LlmResponse, status);
        observation.model = self.model;
        observation.operation = Some("generate".to_string());
        observation.response_id = self.response_id;
        observation.input_tokens = self.input_tokens;
        observation.output_tokens = self.output_tokens;
        observation.cache_creation_input_tokens = self.cache_creation_input_tokens;
        observation.cache_read_input_tokens = self.cache_read_input_tokens;
        observation.tool_names = self.tool_names;
        observation.tool_calls = self.tool_calls;
        observation.finish_reasons = self.finish_reasons;
        observation.reasoning_chars = self.reasoning_chars;
        observation.reasoning_tokens = self.reasoning_tokens;
        observation.streaming = true;
        observation
    }
}

fn detect_sse(frames: &[(Option<&str>, Option<Value>, Option<&str>)]) -> Option<Provider> {
    let mut anthropic = false;
    let mut responses = false;
    let mut gemini = false;
    let mut chat = false;

    for (event_name, parsed, data) in frames {
        if data.is_some_and(|data| data.trim() == "[DONE]") {
            chat = true;
        }
        if let Some(event_name) = event_name {
            match *event_name {
                "message_start"
                | "message_delta"
                | "message_stop"
                | "content_block_start"
                | "content_block_delta"
                | "content_block_stop" => anthropic = true,
                "response.created"
                | "response.output_item.added"
                | "response.output_item.done"
                | "response.completed"
                | "response.failed"
                | "response.incomplete" => responses = true,

                _ => {}
            }
        }
        let Some(parsed) = parsed else {
            continue;
        };
        if parsed.get("choices").is_some() {
            chat = true;
        }
        if parsed.get("candidates").is_some() || parsed.get("usageMetadata").is_some() {
            gemini = true;
        }
        if parsed
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.starts_with("response."))
        {
            responses = true;
        }
        if parsed.get("object").and_then(Value::as_str) == Some("response")
            || parsed
                .get("response")
                .is_some_and(|response| response.is_object())
        {
            responses = true;
        }
        if parsed
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| {
                matches!(
                    kind,
                    "message_start"
                        | "message_delta"
                        | "message_stop"
                        | "content_block_start"
                        | "content_block_delta"
                        | "content_block_stop"
                )
            })
        {
            anthropic = true;
        }
    }

    match (anthropic, responses, gemini, chat) {
        (true, false, false, false) => Some(Provider::Anthropic),
        (false, true, false, false) => Some(Provider::Responses),
        (false, false, true, false) => Some(Provider::Gemini),
        (false, false, false, true) => Some(Provider::Chat),
        _ => None,
    }
}

fn detect(value: &Value, path: Option<&str>) -> Option<Provider> {
    if is_error_body(value) {
        return detect_path(path);
    }
    if value.get("object").and_then(Value::as_str) == Some("response")
        || value.get("type").and_then(Value::as_str) == Some("response")
        || (value.get("output").is_some() && value.get("status").is_some())
        || value
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.starts_with("response."))
    {
        return Some(Provider::Responses);
    }
    if value.get("choices").is_some() {
        return Some(Provider::Chat);
    }
    if value.get("candidates").is_some() || value.get("usageMetadata").is_some() {
        return Some(Provider::Gemini);
    }
    if value.get("type").and_then(Value::as_str) == Some("message")
        && (value.get("content").is_some()
            || value.get("usage").is_some()
            || value.get("stop_reason").is_some()
            || value.get("role").is_some())
    {
        return Some(Provider::Anthropic);
    }
    None
}

fn detect_path(path: Option<&str>) -> Option<Provider> {
    let path = path?;
    if path.contains(":generateContent") || path.contains(":streamGenerateContent") {
        return Some(Provider::Gemini);
    }
    if path.contains("/chat/completions") {
        return Some(Provider::Chat);
    }
    if path.contains("/responses") {
        return Some(Provider::Responses);
    }
    if path.contains("/messages") {
        return Some(Provider::Anthropic);
    }
    None
}

pub(crate) fn is_llm_path(path: Option<&str>) -> bool {
    detect_path(path).is_some()
}

fn is_error_body(value: &Value) -> bool {
    value.get("error").is_some() || value.get("type").and_then(Value::as_str) == Some("error")
}

fn error_observation(provider: Provider) -> CallObservation {
    let mut observation = CallObservation::new(
        provider.protocol(),
        CallKind::LlmResponse,
        CallStatus::Error,
    );
    observation.operation = Some("generate".to_string());
    observation
}

fn parse_non_streaming(
    provider: Provider,
    value: &Value,
    issues: &mut Issues,
) -> Option<CallObservation> {
    let mut observation = CallObservation::new(
        provider.protocol(),
        CallKind::LlmResponse,
        CallStatus::Observed,
    );
    observation.operation = Some("generate".to_string());

    match provider {
        Provider::Anthropic => {
            let id = optional_string(value.get("id"), issues);
            let model = optional_string(value.get("model"), issues);
            let usage = value.get("usage");
            observation.response_id = id.map(str::to_string);
            observation.model = model.map(str::to_string);
            observation.input_tokens =
                count(usage.and_then(|usage| usage.get("input_tokens")), issues);
            observation.output_tokens =
                count(usage.and_then(|usage| usage.get("output_tokens")), issues);
            observation.cache_creation_input_tokens = count(
                usage.and_then(|usage| usage.get("cache_creation_input_tokens")),
                issues,
            );
            observation.cache_read_input_tokens = count(
                usage.and_then(|usage| usage.get("cache_read_input_tokens")),
                issues,
            );
            collect_anthropic_tools(
                value.get("content"),
                &mut observation.tool_names,
                &mut observation.tool_calls,
            );
            if let Some(stop_reason) = value.get("stop_reason") {
                if stop_reason.is_null() {
                    observation.status = CallStatus::Incomplete;
                } else if let Some(reason) = optional_string(Some(stop_reason), issues) {
                    push_unique(&mut observation.finish_reasons, reason);
                    observation.status = CallStatus::Completed;
                }
            }
        }
        Provider::Chat => {
            observation.response_id = optional_string(value.get("id"), issues).map(str::to_string);
            observation.model = optional_string(value.get("model"), issues).map(str::to_string);
            let usage = value.get("usage");
            observation.input_tokens =
                count(usage.and_then(|usage| usage.get("prompt_tokens")), issues);
            observation.output_tokens = count(
                usage.and_then(|usage| usage.get("completion_tokens")),
                issues,
            );
            observation.cache_creation_input_tokens = count(
                usage.and_then(|usage| usage.get("cache_creation_input_tokens")),
                issues,
            );
            observation.cache_read_input_tokens = count(
                usage.and_then(|usage| usage.get("cache_read_input_tokens")),
                issues,
            );
            if observation.cache_read_input_tokens.is_none() {
                observation.cache_read_input_tokens = count(
                    usage
                        .and_then(|usage| usage.get("prompt_tokens_details"))
                        .and_then(|details| details.get("cached_tokens")),
                    issues,
                );
            }
            if let Some(choices) = value.get("choices").and_then(Value::as_array) {
                for choice in choices {
                    if choice.get("finish_reason").is_some_and(Value::is_null) {
                        observation.status = CallStatus::Incomplete;
                    }
                    if let Some(reason) = optional_string(choice.get("finish_reason"), issues) {
                        push_unique(&mut observation.finish_reasons, reason);
                        if observation.status == CallStatus::Observed {
                            observation.status = CallStatus::Completed;
                        }
                    }
                    if let Some(message) = choice.get("message") {
                        collect_chat_tools(
                            message,
                            &mut observation.tool_names,
                            &mut observation.tool_calls,
                            &mut std::collections::BTreeMap::new(),
                        );
                    }
                }
                if choices.iter().any(|choice| {
                    choice
                        .get("finish_reason")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                }) {
                    observation.status = CallStatus::Incomplete;
                }
            }
        }
        Provider::Responses => {
            observation.response_id = optional_string(value.get("id"), issues).map(str::to_string);
            observation.model = optional_string(value.get("model"), issues).map(str::to_string);
            let usage = value.get("usage");
            observation.input_tokens =
                count(usage.and_then(|usage| usage.get("input_tokens")), issues);
            observation.output_tokens =
                count(usage.and_then(|usage| usage.get("output_tokens")), issues);
            observation.cache_creation_input_tokens = count(
                usage.and_then(|usage| usage.get("cache_creation_input_tokens")),
                issues,
            );
            observation.cache_read_input_tokens = count(
                usage.and_then(|usage| usage.get("cache_read_input_tokens")),
                issues,
            );
            if observation.cache_read_input_tokens.is_none() {
                observation.cache_read_input_tokens = count(
                    usage
                        .and_then(|usage| usage.get("input_tokens_details"))
                        .and_then(|details| details.get("cached_tokens")),
                    issues,
                );
            }
            collect_responses_tools(
                value.get("output"),
                &mut observation.tool_names,
                &mut observation.tool_calls,
            );
            if let Some(status) = optional_string(value.get("status"), issues) {
                match status {
                    "incomplete" | "in_progress" => observation.status = CallStatus::Incomplete,
                    "failed" | "cancelled" => observation.status = CallStatus::Error,
                    "completed" => {
                        observation.status = CallStatus::Completed;
                        push_unique(&mut observation.finish_reasons, status);
                    }
                    _ => {}
                }
            }
        }
        Provider::Gemini => {
            observation.response_id =
                optional_string(value.get("responseId"), issues).map(str::to_string);
            observation.model =
                optional_string(value.get("modelVersion"), issues).map(str::to_string);
            if let Some(usage) = value.get("usageMetadata") {
                observation.input_tokens = count(usage.get("promptTokenCount"), issues);
                observation.output_tokens = count(usage.get("candidatesTokenCount"), issues);
                observation.cache_creation_input_tokens =
                    count(usage.get("cacheTokensCreated"), issues);
                observation.cache_read_input_tokens =
                    count(usage.get("cachedContentTokenCount"), issues);
            }
            if let Some(candidates) = value.get("candidates").and_then(Value::as_array) {
                let mut completion = GeminiCandidates::default();
                completion.observe_chunk(value);
                for candidate in candidates {
                    collect_gemini_tools(
                        candidate,
                        &mut observation.tool_names,
                        &mut observation.tool_calls,
                    );
                    if let Some(reason) = candidate.get("finishReason").and_then(Value::as_str) {
                        if reason == "FINISH_REASON_UNSPECIFIED" || reason.is_empty() {
                            // Not finished: the per-candidate state decides.
                        } else if matches!(
                            reason,
                            "MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL"
                        ) {
                            observation.status = CallStatus::Error;
                            push_unique(
                                &mut observation.finish_reasons,
                                &reason.to_ascii_lowercase(),
                            );
                        } else {
                            push_unique(
                                &mut observation.finish_reasons,
                                &reason.to_ascii_lowercase(),
                            );
                        }
                    }
                }
                // A provider-reported call failure outranks incomplete
                // candidates; otherwise every candidate must have finished.
                if observation.status != CallStatus::Error {
                    observation.status = if completion.all_finished() {
                        CallStatus::Completed
                    } else {
                        CallStatus::Incomplete
                    };
                }
            }
        }
    }

    Some(observation)
}

fn collect_anthropic_tools(
    content: Option<&Value>,
    names: &mut Vec<String>,
    calls: &mut Vec<ToolCall>,
) {
    let Some(content) = content.and_then(Value::as_array) else {
        return;
    };
    for block in content {
        if block.get("type").and_then(Value::as_str) == Some("tool_use")
            && let Some(name) = block.get("name").and_then(Value::as_str)
        {
            push_provider_tool(
                names,
                calls,
                ToolCall {
                    id: block.get("id").and_then(Value::as_str).map(str::to_string),
                    name: name.to_string(),
                    index: None,
                    arguments_digest: arguments_digest(block.get("input")),
                },
            );
        }
    }
}

/// One provider proposal, de-duplicated within a single observation. Fragment
/// upgrades (id/name arriving in later chunks) are merged by the streaming
/// state before this point.
fn push_provider_tool(names: &mut Vec<String>, calls: &mut Vec<ToolCall>, call: ToolCall) {
    push_unique(names, &call.name);
    let duplicate = calls.iter().any(|existing| match (&existing.id, &call.id) {
        (Some(left), Some(right)) => left == right,
        (None, None) => {
            existing.name == call.name
                && existing.index == call.index
                && existing.arguments_digest == call.arguments_digest
        }
        _ => false,
    });
    if !duplicate {
        calls.push(call);
    }
}

/// Chat Completions tool calls. Streaming fragments are keyed by the provider
/// tool index and reassembled into `fragments`; a complete non-streaming call
/// carries its arguments in one string and is digested immediately.
fn collect_chat_tools(
    message: &Value,
    names: &mut Vec<String>,
    calls: &mut Vec<ToolCall>,
    fragments: &mut std::collections::BTreeMap<u64, String>,
) {
    if let Some(tool_calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in tool_calls {
            let function = call.get("function");
            let id = call.get("id").and_then(Value::as_str);
            let name = function
                .and_then(|function| function.get("name"))
                .and_then(Value::as_str);
            let arguments = function.and_then(|function| function.get("arguments"));
            match call.get("index").and_then(Value::as_u64) {
                Some(index) => {
                    if let Some(name) = name {
                        push_unique(names, name);
                    }
                    if let Some(existing) = calls.iter_mut().find(|call| call.index == Some(index))
                    {
                        if existing.id.is_none() {
                            existing.id = id.map(str::to_string);
                        }
                        if existing.name.is_empty()
                            && let Some(name) = name
                        {
                            existing.name = name.to_string();
                        }
                    } else if let Some(name) = name {
                        calls.push(ToolCall::new(
                            id.map(str::to_string),
                            name.to_string(),
                            Some(index),
                        ));
                    }
                    if let Some(fragment) = arguments.and_then(Value::as_str) {
                        fragments.entry(index).or_default().push_str(fragment);
                    }
                }
                None => {
                    if let Some(name) = name {
                        push_provider_tool(
                            names,
                            calls,
                            ToolCall {
                                id: id.map(str::to_string),
                                name: name.to_string(),
                                index: None,
                                arguments_digest: arguments_digest_from_value(arguments),
                            },
                        );
                    }
                }
            }
        }
    }
    // Legacy single `function_call` shape.
    if let Some(call) = message.get("function_call")
        && let Some(name) = call.get("name").and_then(Value::as_str)
    {
        push_provider_tool(
            names,
            calls,
            ToolCall {
                id: call.get("id").and_then(Value::as_str).map(str::to_string),
                name: name.to_string(),
                index: None,
                arguments_digest: arguments_digest_from_value(call.get("arguments")),
            },
        );
    }
}

fn push_responses_call(item: &Value, calls: &mut Vec<ToolCall>) {
    let Some(name) = item.get("name").and_then(Value::as_str) else {
        return;
    };
    let call = ToolCall {
        id: item
            .get("call_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        name: name.to_string(),
        index: item.get("index").and_then(Value::as_u64),
        arguments_digest: arguments_digest_from_value(item.get("arguments")),
    };
    let duplicate = calls.iter().any(|existing| match (&existing.id, &call.id) {
        (Some(left), Some(right)) => left == right,
        (None, None) => {
            existing.name == call.name
                && existing.index == call.index
                && existing.arguments_digest == call.arguments_digest
        }
        _ => false,
    });
    if !duplicate {
        calls.push(call);
    }
}

fn collect_responses_tools(
    output: Option<&Value>,
    names: &mut Vec<String>,
    calls: &mut Vec<ToolCall>,
) {
    let Some(output) = output.and_then(Value::as_array) else {
        return;
    };
    for item in output {
        if item.get("type").and_then(Value::as_str) == Some("function_call")
            && let Some(name) = item.get("name").and_then(Value::as_str)
        {
            push_unique(names, name);
            push_responses_call(item, calls);
        }
    }
}

fn collect_gemini_tools(candidate: &Value, names: &mut Vec<String>, calls: &mut Vec<ToolCall>) {
    let Some(parts) = candidate
        .get("content")
        .and_then(|content| content.get("parts"))
        .and_then(Value::as_array)
    else {
        return;
    };
    for part in parts {
        if let Some(call) = part.get("functionCall")
            && let Some(name) = call.get("name").and_then(Value::as_str)
        {
            push_provider_tool(
                names,
                calls,
                ToolCall {
                    id: None,
                    name: name.to_string(),
                    index: None,
                    arguments_digest: arguments_digest(call.get("args")),
                },
            );
        }
    }
}
