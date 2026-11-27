// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Versioned, metadata-only call observation DTO shared by the collector, the
//! artifact API and the frontend golden fixture.
//!
//! The wire field order matches `docs/contracts/telemetry-api-v1.md`:
//! absent optional values serialize as `null`, counters stay `u64`, and the
//! timing fields are always unknown in this work package because request /
//! response pairing has not been established.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Digest;

pub const CALL_OBSERVATION_SCHEMA: &str = "mtagentlens.call-observation/v1";

/// Provider protocol inferred from response structure, never from hostname or
/// product identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallProtocol {
    #[serde(rename = "anthropic")]
    Anthropic,
    #[serde(rename = "openai_chat")]
    OpenAiChat,
    #[serde(rename = "openai_responses")]
    OpenAiResponses,
    #[serde(rename = "gemini")]
    Gemini,
    #[serde(rename = "mcp")]
    Mcp,
}

/// One protocol observation. Request and response stays separate: a
/// completed MCP response is protocol completion, not tool execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallKind {
    #[serde(rename = "llm_response")]
    LlmResponse,
    #[serde(rename = "mcp_request")]
    McpRequest,
    #[serde(rename = "mcp_response")]
    McpResponse,
    #[serde(rename = "mcp_notification")]
    McpNotification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallStatus {
    #[serde(rename = "observed")]
    Observed,
    #[serde(rename = "completed")]
    Completed,
    #[serde(rename = "incomplete")]
    Incomplete,
    #[serde(rename = "error")]
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RpcIdType {
    #[serde(rename = "string")]
    String,
    #[serde(rename = "number")]
    Number,
}

/// Captured JSON-RPC id with its JSON type kept explicit. Numeric ids use
/// their exact signed or unsigned decimal representation, so `"1"` and `1`
/// never collapse into the same value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcId {
    #[serde(rename = "type")]
    pub r#type: RpcIdType,
    pub value: String,
}

/// One provider-proposed tool call. `id` is the provider's stable call id when
/// one was captured (Anthropic `toolu_*`, OpenAI `call_*`, Responses
/// `call_id`); Gemini exposes none, so an absent id is the honest value.
///
/// `arguments_digest` is the sha256 of the canonical JSON arguments and is
/// only present when the complete arguments were captured. It is the sole
/// witness allowed to link a proposal to an MCP dispatch; tool names are never
/// enough.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: Option<String>,
    pub name: String,
    pub index: Option<u64>,
    #[serde(default)]
    pub arguments_digest: Option<String>,
}

impl ToolCall {
    pub fn new(id: Option<String>, name: String, index: Option<u64>) -> Self {
        Self {
            id,
            name,
            index,
            arguments_digest: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallObservation {
    pub schema: String,
    pub protocol: CallProtocol,
    pub kind: CallKind,
    pub status: CallStatus,
    pub model: Option<String>,
    pub operation: Option<String>,
    pub response_id: Option<String>,
    pub rpc_id: Option<RpcId>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub tool_names: Vec<String>,
    /// Structured provider tool calls, keeping `tool_names` for compatibility.
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    /// Canonical sha256 of an MCP `tools/call` arguments object (dispatch
    /// side of the proposal→dispatch join). `None` when not witnessed.
    #[serde(default)]
    pub arguments_digest: Option<String>,
    pub finish_reasons: Vec<String>,
    /// Reasoning bytes witnessed in the SSE stream (thinking/reasoning_content).
    /// The text itself is never stored; this is a volume witness only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_chars: Option<u64>,
    /// Provider-reported reasoning tokens, only when the provider exposes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    pub streaming: bool,
    /// Always `None` in this work package: syscall or stream duration is not
    /// evidence of request latency and must not be reused here.
    pub latency_ns: Option<u64>,
    /// Always `None` in this work package: first content time needs a paired
    /// request and is not inferred from SSE processor timing.
    pub ttft_ns: Option<u64>,
}

impl CallObservation {
    pub fn new(protocol: CallProtocol, kind: CallKind, status: CallStatus) -> Self {
        Self {
            schema: CALL_OBSERVATION_SCHEMA.to_string(),
            protocol,
            kind,
            status,
            model: None,
            operation: None,
            response_id: None,
            rpc_id: None,
            input_tokens: None,
            output_tokens: None,
            cache_creation_input_tokens: None,
            cache_read_input_tokens: None,
            tool_names: Vec::new(),
            tool_calls: Vec::new(),
            arguments_digest: None,
            finish_reasons: Vec::new(),
            reasoning_chars: None,
            reasoning_tokens: None,
            streaming: false,
            latency_ns: None,
            ttft_ns: None,
        }
    }
}

/// Parse-state diagnostics attached to the annotated event, never to a
/// fabricated observation. Values are stable, non-secret state names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Diagnostic {
    Incomplete,
    Invalid,
    Limit,
}

impl Diagnostic {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Incomplete => "incomplete",
            Self::Invalid => "invalid",
            Self::Limit => "limit",
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Issues {
    pub(crate) incomplete: bool,
    pub(crate) invalid: bool,
    pub(crate) limit: bool,
}

impl Issues {
    pub(crate) fn note(&mut self, diagnostic: Diagnostic) {
        match diagnostic {
            Diagnostic::Incomplete => self.incomplete = true,
            Diagnostic::Invalid => self.invalid = true,
            Diagnostic::Limit => self.limit = true,
        }
    }

    pub(crate) fn diagnostic(self) -> Option<Diagnostic> {
        if self.limit {
            Some(Diagnostic::Limit)
        } else if self.incomplete {
            // A lost/reset stream explains any malformed continuation that
            // follows it; report the causal state, not the symptom.
            Some(Diagnostic::Incomplete)
        } else if self.invalid {
            Some(Diagnostic::Invalid)
        } else {
            None
        }
    }
}

/// Observed zero stays `Some(0)`; absent/null stays `None`; a fractional,
/// negative or overflowing number is invalid and becomes `None`.
pub(crate) fn count(value: Option<&Value>, issues: &mut Issues) -> Option<u64> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::Number(number)) => match number.as_u64() {
            Some(value) => Some(value),
            None => {
                issues.invalid = true;
                None
            }
        },
        Some(_) => {
            issues.invalid = true;
            None
        }
    }
}

/// Streaming usage arrives in several chunks. Only fields actually observed
/// update the aggregate; an absent field never erases an earlier value.
pub(crate) fn update_count(target: &mut Option<u64>, value: Option<&Value>, issues: &mut Issues) {
    match value {
        None | Some(Value::Null) => {}
        value => {
            *target = count(value, issues);
        }
    }
}

pub(crate) fn optional_string<'a>(
    value: Option<&'a Value>,
    issues: &mut Issues,
) -> Option<&'a str> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if value.is_empty() => None,
        Some(Value::String(value)) => Some(value),
        Some(_) => {
            issues.invalid = true;
            None
        }
    }
}

pub(crate) fn push_unique(values: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !values.iter().any(|existing| existing == value) {
        values.push(value.to_string());
    }
}

/// Completion state of the Gemini candidates observed in one response.
///
/// Candidates are independent alternatives: each carries its own
/// `finishReason`, and `responseId` identifies the enclosing response. A
/// response is complete only once every candidate that was actually observed
/// has reported a concrete reason, so the first candidate to finish must not
/// terminate the others. `FINISH_REASON_UNSPECIFIED` is the schema's
/// not-finished placeholder and never counts as completion.
#[derive(Debug, Default)]
pub(crate) struct GeminiCandidates {
    /// Candidate index → whether a concrete `finishReason` was observed.
    states: std::collections::BTreeMap<u64, bool>,
    /// A candidate reported a provider-side tool-call failure
    /// (`MALFORMED_FUNCTION_CALL` / `UNEXPECTED_TOOL_CALL`). The stream still
    /// terminates, but the observation must not read as success.
    error: bool,
}

impl GeminiCandidates {
    /// Record one wire chunk that may carry `candidates[]`.
    ///
    /// Candidates are keyed by their own `index`. Only when no candidate in
    /// the chunk declares an index (synthetic/short fixtures) is the array
    /// position used, which is stable for the single-candidate streams that
    /// shape is seen in.
    pub(crate) fn observe_chunk(&mut self, value: &Value) {
        let Some(candidates) = value.get("candidates").and_then(Value::as_array) else {
            return;
        };
        if candidates.is_empty() {
            return;
        }
        let indexed = candidates
            .iter()
            .any(|candidate| candidate.get("index").and_then(Value::as_u64).is_some());
        for (position, candidate) in candidates.iter().enumerate() {
            let index = candidate
                .get("index")
                .and_then(Value::as_u64)
                .or_else(|| (!indexed).then_some(position as u64));
            let Some(index) = index else {
                continue;
            };
            let finished = candidate
                .get("finishReason")
                .and_then(Value::as_str)
                .is_some_and(|reason| !reason.is_empty() && reason != "FINISH_REASON_UNSPECIFIED");
            let state = self.states.entry(index).or_insert(false);
            *state = *state || finished;
            if candidate
                .get("finishReason")
                .and_then(Value::as_str)
                .is_some_and(|reason| {
                    matches!(reason, "MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL")
                })
            {
                self.error = true;
            }
        }
    }

    /// Every observed candidate reached a concrete `finishReason`. An empty
    /// observation (no candidates at all) is not completion.
    pub(crate) fn all_finished(&self) -> bool {
        !self.states.is_empty() && self.states.values().all(|finished| *finished)
    }

    /// A provider-reported tool-call failure was observed for some candidate.
    pub(crate) fn has_error(&self) -> bool {
        self.error
    }
}

/// Canonical JSON: object keys sorted recursively, compact separators. The
/// digest is stable across providers so the same invocation always hashes the
/// same regardless of key order.
pub(crate) fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = String::from("{");
            for (position, key) in keys.iter().enumerate() {
                if position > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push(':');
                out.push_str(&canonical_json(&map[*key]));
            }
            out.push('}');
            out
        }
        Value::Array(items) => {
            let rendered: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", rendered.join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// sha256 of the canonical arguments object. `null`/missing arguments stay
/// `None`: a digest of nothing is not a witness.
pub(crate) fn arguments_digest(arguments: Option<&Value>) -> Option<String> {
    let arguments = arguments.filter(|value| !value.is_null())?;
    Some(hex::encode(sha2::Sha256::digest(
        canonical_json(arguments).as_bytes(),
    )))
}

/// Accepts either an already-parsed arguments object or the JSON-encoded
/// string form providers use (`function.arguments`). Unparseable strings are
/// unobserved, not guessed.
pub(crate) fn arguments_digest_from_value(arguments: Option<&Value>) -> Option<String> {
    match arguments {
        Some(Value::String(encoded)) => {
            let parsed: Value = serde_json::from_str(encoded).ok()?;
            arguments_digest(Some(&parsed))
        }
        other => arguments_digest(other),
    }
}

#[cfg(test)]
mod digest_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_digest_is_key_order_independent() {
        let left = arguments_digest(Some(&json!({"a": 1, "b": {"y": 2, "x": [1, 2]}}))).unwrap();
        let right = arguments_digest(Some(&json!({"b": {"x": [1, 2], "y": 2}, "a": 1}))).unwrap();
        assert_eq!(left, right);
        assert_eq!(left.len(), 64);
        assert_ne!(
            left,
            arguments_digest(Some(&json!({"a": 2, "b": {"y": 2, "x": [1, 2]}}))).unwrap()
        );
    }

    #[test]
    fn missing_or_unparseable_arguments_have_no_digest() {
        assert!(arguments_digest(None).is_none());
        assert!(arguments_digest(Some(&Value::Null)).is_none());
        assert!(arguments_digest_from_value(Some(&json!("not json"))).is_none());
        assert!(
            arguments_digest_from_value(Some(&json!("{\"path\":\"/tmp\"}"))).is_some(),
            "string-encoded arguments are parsed, not hashed as text"
        );
    }
}
