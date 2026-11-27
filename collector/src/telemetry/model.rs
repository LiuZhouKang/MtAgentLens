// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Run-scoped telemetry read models for the sessions API.
//!
//! These are projections over the existing events artifact, not a second
//! source of truth. Unknown values stay `None`; the UI must render them as
//! `—`, never as zero. Every derived value must point back to artifact
//! events; the `provenance`/`mtl_observation_id` fields carry that link.

use serde::Serialize;

pub const TELEMETRY_SCHEMA: &str = "mtagentlens.telemetry/v1";
pub const SESSIONS_SCHEMA: &str = "mtagentlens.sessions/v1";
pub const STATUS_SCHEMA: &str = "mtagentlens.status/v1";
pub const SPANS_SCHEMA: &str = "mtagentlens.spans/v1";
pub const STATES_SCHEMA: &str = "mtagentlens.states/v1";
pub const MEMORY_SCHEMA: &str = "mtagentlens.memory/v1";
pub const MEMORY_GRAPH_SCHEMA: &str = "mtagentlens.memory-graph/v1";
pub const SESSIONS_INDEX_SCHEMA: &str = "mtagentlens.sessions-index/v1";

/// Fact-layer pairing diagnostics shared by every telemetry endpoint.
///
/// `pairing` is one of `unavailable|partial|paired|ambiguous`; every counter
/// is a witness count, never an estimate.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Diagnostics {
    /// Compatibility flag: true when the projection had to bound the artifact
    /// (tail window, oversized line skip, or explicit warming placeholder).
    pub truncated: bool,
    /// True when `MAX_EVENTS`/`MAX_BYTES` dropped the *oldest* events and the
    /// response is a tail window. Newest events are never dropped by caps.
    pub window_truncated: bool,
    /// True when the response was served before the first projection snapshot
    /// was published. Values are absent, not zero.
    pub warming: bool,
    pub window_start_ns: Option<u64>,
    pub window_end_ns: Option<u64>,
    pub unknown_fields: Vec<String>,
    pub synthetic_ids: bool,
    pub source: String,
    pub drops: u64,
    pub line_errors: u64,
    pub pairing: String,
    pub requests_total: u64,
    pub requests_paired: u64,
    pub requests_ambiguous: u64,
    pub requests_unpaired: u64,
    pub tools_proposed: u64,
    pub tools_dispatched: u64,
    pub tools_paired: u64,
    pub ttft_requests: u64,
    pub unattributed_effects: u64,
    pub open_spans: u64,
    /// True when the span tree was clipped by the per-session span bound.
    /// A clipped tree is still a truthful prefix (ancestors precede children)
    /// but must not be read as the complete span population.
    pub spans_truncated: bool,
}

impl Default for Diagnostics {
    fn default() -> Self {
        Self {
            truncated: false,
            window_truncated: false,
            warming: false,
            window_start_ns: None,
            window_end_ns: None,
            unknown_fields: Vec::new(),
            synthetic_ids: true,
            source: "events_artifact".to_string(),
            drops: 0,
            line_errors: 0,
            pairing: "unavailable".to_string(),
            requests_total: 0,
            requests_paired: 0,
            requests_ambiguous: 0,
            requests_unpaired: 0,
            tools_proposed: 0,
            tools_dispatched: 0,
            tools_paired: 0,
            ttft_requests: 0,
            unattributed_effects: 0,
            open_spans: 0,
            spans_truncated: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AgentIdentity {
    pub id: String,
    pub name: String,
    pub basis: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SessionSummary {
    pub session_id: String,
    pub run_id: String,
    pub derivation: String,
    pub profile: String,
    pub agent: Option<AgentIdentity>,
    pub root_pid: Option<u32>,
    pub root_start_ns: Option<u64>,
    pub started_at_ns: Option<u64>,
    pub ended_at_ns: Option<u64>,
    pub wall_ms: Option<u64>,
    pub status: String,
    pub requests: u64,
    pub llm_ms: Option<u64>,
    pub tool_sum_ms: Option<u64>,
    pub ttft_avg_ms: Option<u64>,
    pub ttft_requests: u64,
    pub pairing: String,
    pub spans: u64,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub model: Option<String>,
    pub tool_calls: u64,
    pub errors: u64,
    pub processes: u64,
    pub files: u64,
    pub network: u64,
    /// Memory span counts for this session (paths are never part of the model).
    pub memory_reads: u64,
    pub memory_writes: u64,
    /// Distinct memory targets (sha256 digests), never paths.
    pub memory_targets: u64,
    /// Sum of witnessed reasoning bytes across LLM requests in this session.
    pub reasoning_chars: u64,
    /// Number of LLM request spans that witnessed reasoning bytes.
    pub reasoning_requests: u64,
    /// Provider-reported reasoning tokens (only when witnessed).
    pub reasoning_tokens: u64,
    /// Sum of list-price estimates for requests that could be priced. `None`
    /// when no request was priceable; this is never a billed cost and never
    /// evidence of provider identity (see `cost_kind`).
    pub cost_micros: Option<u64>,
    pub cost_currency: Option<String>,
    pub cost_kind: Option<String>,
    pub cost_price_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SessionsResponse {
    pub schema: String,
    pub run_id: String,
    pub data: Vec<SessionSummary>,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TrajectoryRow {
    pub row_id: String,
    pub kind: String,
    pub timestamp_ns: u64,
    pub end_timestamp_ns: Option<u64>,
    pub duration_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub parent_span_id: Option<String>,
    pub pairing: Option<String>,
    pub tool_call_id: Option<String>,
    pub provenance: Option<String>,
    pub status: String,
    pub title: String,
    pub detail: Option<String>,
    pub model: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub tool_name: Option<String>,
    pub agent: Option<AgentIdentity>,
    pub span_id: String,
    /// Per-request list-price estimate; `None` for non-request rows and for
    /// requests whose model/price/usage was not witnessed.
    pub cost_micros: Option<u64>,
    pub cost_currency: Option<String>,
    pub cost_kind: Option<String>,
    pub cost_price_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TrajectoryResponse {
    pub schema: String,
    pub run_id: String,
    pub session_id: String,
    pub data: Vec<TrajectoryRow>,
    /// Keyset cursor for the next page; `None` when the page is complete.
    pub next_cursor: Option<String>,
    pub exhausted: bool,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StatsResponse {
    pub schema: String,
    pub run_id: String,
    pub session_id: String,
    pub data: StatsData,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StatsData {
    pub requests: u64,
    pub paired_requests: u64,
    pub ambiguous_requests: u64,
    pub unpaired_requests: u64,
    pub llm_ms: Option<u64>,
    pub tool_sum_ms: Option<u64>,
    pub tool_union_ms: Option<u64>,
    pub ttft_sum_ms: Option<u64>,
    pub ttft_requests: u64,
    pub decode_ms: Option<u64>,
    pub decode_tokens: Option<u64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub prompt_total_tokens: Option<u64>,
    pub cache_hit_rate: Option<f64>,
    pub wall_ms: Option<u64>,
    pub derivation: String,
    pub model: Option<String>,
    /// Sum of list-price estimates for priced requests; `None` when none were
    /// priced. Never a billed cost.
    pub cost_micros: Option<u64>,
    pub cost_currency: Option<String>,
    pub cost_kind: Option<String>,
    pub cost_price_version: Option<String>,
    /// Number of requests (denominator) that contributed a non-null estimate;
    /// coverage is `cost_priced_requests / requests`.
    pub cost_priced_requests: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InspectorRow {
    pub seq: u64,
    pub kind: String,
    pub timestamp_ns: u64,
    pub pid: u32,
    pub comm: String,
    pub summary: String,
    pub raw: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InspectorResponse {
    pub schema: String,
    pub run_id: String,
    pub session_id: String,
    pub data: Vec<InspectorRow>,
    pub next_cursor: Option<String>,
    pub exhausted: bool,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct StatusAgent {
    pub id: String,
    pub display_name: String,
    pub runtime: String,
    pub tls: String,
    pub evidence: String,
    pub protocols: Vec<String>,
    pub tool_count: u64,
    pub limits_count: u64,
}

// ── /spans: OTLP-shaped span tree ────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SpansResponse {
    pub schema: String,
    pub run_id: String,
    pub session_id: String,
    pub data: SpansData,
    /// Keyset cursor for the next span page; `None` when complete.
    pub next_cursor: Option<String>,
    pub exhausted: bool,
    pub diagnostics: Diagnostics,
}

/// One row of the cross-run sessions index (`GET /api/sessions`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SessionIndexRow {
    pub run_id: String,
    pub session_id: String,
    pub agent: Option<AgentIdentity>,
    pub model: Option<String>,
    pub status: String,
    pub requests: u64,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub wall_ms: Option<u64>,
    pub pairing: String,
    pub spans: u64,
    /// Memory operations witnessed in this session (semantic_kind memory_*).
    /// Paths are never part of the index.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub memory_reads: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub memory_writes: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub memory_targets: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub reasoning_chars: u64,
    pub started_at_ns: Option<u64>,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SessionIndexResponse {
    pub schema: String,
    pub data: Vec<SessionIndexRow>,
    pub next_cursor: Option<String>,
    pub exhausted: bool,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SpansData {
    pub trace_id: String,
    pub spans: Vec<Span>,
}

/// OTLP JSON-shaped span. Parent links only exist when the artifact witnessed
/// them; unwitnessed links stay `None` and carry `mtl.link.basis`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Span {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    pub kind: String,
    /// Canonical semantic kind derived from the witnessed `mtl.span.kind`.
    /// This is an internal taxonomy; it does not claim OpenInference export
    /// compatibility (the export registry still forbids `openinference.*`).
    pub semantic_kind: String,
    pub start_time_ns: u64,
    pub end_time_ns: Option<u64>,
    pub duration_ms: Option<u64>,
    pub status: SpanStatus,
    pub attributes: Vec<Attribute>,
    pub events: Vec<SpanEvent>,
    pub mtl_observation_id: Option<String>,
    pub open: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SpanStatus {
    pub code: String,
    pub message: Option<String>,
}

impl SpanStatus {
    pub fn unset() -> Self {
        Self {
            code: "UNSET".to_string(),
            message: None,
        }
    }

    pub fn ok() -> Self {
        Self {
            code: "OK".to_string(),
            message: None,
        }
    }

    pub fn error(message: Option<String>) -> Self {
        Self {
            code: "ERROR".to_string(),
            message,
        }
    }
}

/// Heuristic: is this path an agent memory/instruction store?
///
/// This is deliberately a *classification* only; the path itself is not
/// exported as a span attribute. False positives are possible, so consumers
/// must treat `memory` as a heuristic label, not a proof of intent.
pub fn is_agent_memory_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let basename = lower.rsplit('/').next().unwrap_or(lower.as_str());
    matches!(
        basename,
        "memory.md" | "memory.json" | "memories.md" | "memories.json"
    ) || lower.contains("/.claude/")
        || lower.contains("/.cursor/")
        || lower.contains("/.codex/")
        || lower.contains("/memory/")
        || lower.contains("/memories/")
        || lower.contains("/session-state/")
        || lower.contains("/agent-state/")
}

/// Map the witnessed local span kind to the internal canonical taxonomy.
pub fn semantic_kind_for(kind: &str) -> &'static str {
    match kind {
        "session" => "agent",
        "request" => "llm",
        "tool_proposed" | "tool_dispatched" => "tool",
        "process" => "process",
        "file" | "network" => "effect",
        _ => "unknown",
    }
}

/// File effects become `memory` when the target path matches the heuristic
/// memory/instruction stores; other file effects stay `effect`.
pub fn semantic_kind_for_effect(
    kind: &str,
    filepath: Option<&str>,
    access_type: Option<&str>,
    event_name: &str,
) -> &'static str {
    if kind != "file" || !filepath.is_some_and(is_agent_memory_path) {
        return semantic_kind_for(kind);
    }
    let access = access_type.unwrap_or_default().to_ascii_lowercase();
    let writes = event_name == "FILE_WRITE"
        || event_name == "FILE_UNLINK"
        || event_name == "FILE_RENAME"
        || event_name == "FILE_TRUNCATE"
        || access.contains("write")
        || access.contains("append")
        || access.contains("create")
        || access.contains("truncate");
    if writes {
        "memory_write"
    } else if event_name == "FILE_READ" || event_name == "FILE_OPEN" || access.contains("read") {
        "memory_read"
    } else {
        "memory"
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SpanEvent {
    pub name: String,
    pub time_ns: u64,
    pub attributes: Vec<Attribute>,
}

/// OTLP JSON attribute value: exactly one union member is present.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct AttributeValue {
    #[serde(rename = "stringValue", skip_serializing_if = "Option::is_none")]
    pub string_value: Option<String>,
    #[serde(rename = "intValue", skip_serializing_if = "Option::is_none")]
    pub int_value: Option<String>,
    #[serde(rename = "doubleValue", skip_serializing_if = "Option::is_none")]
    pub double_value: Option<f64>,
    #[serde(rename = "boolValue", skip_serializing_if = "Option::is_none")]
    pub bool_value: Option<bool>,
    /// OTLP JSON array value: `{"arrayValue": {"values": [...]}}`.
    ///
    /// Semantic conventions that require an array (for example
    /// `gen_ai.response.finish_reasons` is `string[]`) must use this member
    /// instead of a comma-joined string, so a compliant consumer can parse the
    /// value without knowing our separator convention.
    #[serde(rename = "arrayValue", skip_serializing_if = "Option::is_none")]
    pub array_value: Option<AttributeArrayValue>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct AttributeArrayValue {
    pub values: Vec<AttributeValue>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Attribute {
    pub key: String,
    pub value: AttributeValue,
}

impl Attribute {
    pub fn string(key: &str, value: impl Into<String>) -> Self {
        Self {
            key: key.to_string(),
            value: AttributeValue {
                string_value: Some(value.into()),
                ..AttributeValue::default()
            },
        }
    }

    /// OTLP JSON encodes int64 attributes as decimal strings.
    pub fn int(key: &str, value: u64) -> Self {
        Self {
            key: key.to_string(),
            value: AttributeValue {
                int_value: Some(value.to_string()),
                ..AttributeValue::default()
            },
        }
    }

    pub fn bool(key: &str, value: bool) -> Self {
        Self {
            key: key.to_string(),
            value: AttributeValue {
                bool_value: Some(value),
                ..AttributeValue::default()
            },
        }
    }

    /// OTLP `string[]` attribute. Used where the semantic convention requires
    /// an array (e.g. `gen_ai.response.finish_reasons`); never comma-join.
    pub fn string_array<I, S>(key: &str, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            key: key.to_string(),
            value: AttributeValue {
                array_value: Some(AttributeArrayValue {
                    values: values
                        .into_iter()
                        .map(|value| AttributeValue {
                            string_value: Some(value.into()),
                            ..AttributeValue::default()
                        })
                        .collect(),
                }),
                ..AttributeValue::default()
            },
        }
    }
}
