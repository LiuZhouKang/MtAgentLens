// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! OTLP/HTTP JSON interop: a strict exporter and a bounded importer.
//!
//! Export posture (ADR-0026, OTLP spec 1.11.1, GenAI semconv
//! `e6658f14c9d9ea0760825f029cb82e7673f48fab`):
//!
//! * two scopes — `io.mtagentlens.telemetry` (passive, `mtl.*` only) and
//!   `io.mtagentlens.imported` (authority spans that passed all three GenAI
//!   gates). A span never carries `gen_ai.*` in the telemetry scope.
//! * GenAI gates: witnessed `gen_ai.operation.name`/`mtl.operation.name`,
//!   provider basis `config|import` supplied explicitly by
//!   [`ExportAuthority`] (never inferred from SNI/host), and a closed exchange
//!   (`end_time_ns` present, `mtl.open=false`).
//! * `gen_ai.response.finish_reasons` is an OTLP `arrayValue` here even though
//!   the frozen projection stores a comma-joined string; normalization happens
//!   in the exporter, not in the projection.
//! * token fields are only exported from *canonical* witnesses
//!   (`mtl.usage.canonical.*` / non-zero cache witnesses); raw provider counts
//!   stay under `mtl.usage.provider.*`. Zero/unknown tokens are not written as
//!   `gen_ai.usage.*`.
//! * ids are the projection's deterministic synthetic ids; no `traceparent`
//!   header or W3C upstream claim is invented. Invalid ids reject the span.
//!
//! Import preserves native ids and the producing scope name, marks data
//! `derivation=import` / `source=import`, and rejects non-OTLP payloads,
//! oversized payloads and span floods explicitly instead of guessing.
//!
//! Span `links` are not fabricated: the frozen model has no `links` field and
//! the artifact witnesses relationships through `parent_span_id` + attributes,
//! both of which are exported. Span `events` are exported as witnessed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::attributes::{self, IMPORTED_SCOPE, TELEMETRY_SCOPE};
use super::model::{
    Attribute, AttributeValue, Diagnostics, SessionSummary, Span, SpanEvent, SpanStatus, SpansData,
    semantic_kind_for,
};
use super::projection::ProjectedRun;

/// Pinned OTLP specification version used by this mapper.
pub const OTLP_SPEC_VERSION: &str = "1.11.1";
pub const SCOPE_VERSION: &str = "v1";
pub const SERVICE_NAME: &str = "mtagentlens";
pub const DEFAULT_MAX_EXPORT_SPANS: usize = 5_000;
pub const DEFAULT_MAX_EXPORT_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_MAX_IMPORT_SPANS: usize = 50_000;
pub const MAX_ATTRIBUTES_PER_SPAN: usize = 128;

// OTLP/JSON enum values are integers; the protobuf enum *names* must not be used.
const SPAN_KIND_INTERNAL: i64 = 1;
const SPAN_KIND_SERVER: i64 = 2;
const SPAN_KIND_CLIENT: i64 = 3;
const SPAN_KIND_PRODUCER: i64 = 4;
const SPAN_KIND_CONSUMER: i64 = 5;

const STATUS_UNSET: i64 = 0;
const STATUS_OK: i64 = 1;
const STATUS_ERROR: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    InvalidProviderName(String),
    EmptyRun,
    TooLarge { limit: usize, actual: usize },
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidProviderName(name) => write!(
                formatter,
                "provider name `{name}` is not in the pinned registry; refusing to fabricate gen_ai.provider.name"
            ),
            Self::EmptyRun => write!(formatter, "run has no sessions/spans to export"),
            Self::TooLarge { limit, actual } => write!(
                formatter,
                "serialized OTLP payload exceeds the configured bound ({actual} > {limit} bytes)"
            ),
        }
    }
}

impl std::error::Error for ExportError {}

/// What the run can claim about provider identity. Only an explicit
/// config/import witness may open the GenAI gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportAuthority {
    pub provider_name: String,
    pub basis: ProviderBasis,
}

impl ExportAuthority {
    pub fn new(
        provider_name: impl Into<String>,
        basis: ProviderBasis,
    ) -> Result<Self, ExportError> {
        let provider_name = provider_name.into();
        if !attributes::is_known_provider(&provider_name) {
            return Err(ExportError::InvalidProviderName(provider_name));
        }
        Ok(Self {
            provider_name,
            basis,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderBasis {
    Config,
    Import,
}

impl ProviderBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Import => "import",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Passive,
    Imported,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passive => "passive",
            Self::Imported => "imported",
        }
    }
}

/// Audit value of the branch the exporter actually took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportPosture {
    LocalOnly,
    MtlScope,
    GenaiScope,
}

impl ExportPosture {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalOnly => "local_only",
            Self::MtlScope => "mtl_scope",
            Self::GenaiScope => "genai_scope",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    /// `None` means the run has no config/import provider witness: every span
    /// is exported as passive `mtl.*` only.
    pub authority: Option<ExportAuthority>,
    /// `artifact` / `ebpf` / `import`.
    pub source: String,
    pub max_spans: usize,
    pub max_payload_bytes: usize,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            authority: None,
            source: "artifact".to_string(),
            max_spans: DEFAULT_MAX_EXPORT_SPANS,
            max_payload_bytes: DEFAULT_MAX_EXPORT_BYTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportOutcome {
    /// OTLP/JSON `ExportTraceServiceRequest` payload.
    pub payload: Value,
    /// Pinned OTLP spec this payload targets (recorded for audit).
    pub otlp_spec_version: &'static str,
    pub posture: ExportPosture,
    pub telemetry_spans: usize,
    pub genai_spans: usize,
    /// Spans dropped because they could not be represented (invalid ids,
    /// unregistered attributes) or did not fit the batch bounds.
    pub rejected_spans: usize,
    pub rejection_reasons: Vec<String>,
}

impl ExportOutcome {
    /// OTLP/HTTP response body. Full success has no `partialSuccess` member;
    /// partial success is HTTP 200 + `partialSuccess` and MUST NOT be retried.
    pub fn http_response_body(&self) -> Value {
        if self.rejected_spans == 0 {
            return json!({});
        }
        json!({
            "partialSuccess": {
                "rejectedSpans": self.rejected_spans.to_string(),
                "errorMessage": self.rejection_reasons.join("; ")
            }
        })
    }

    pub fn to_json_string(&self) -> Result<String, ExportError> {
        serde_json::to_string(&self.payload).map_err(|_| ExportError::EmptyRun)
    }

    pub fn total_spans(&self) -> usize {
        self.telemetry_spans + self.genai_spans
    }
}

enum GenaiPlan {
    Inference { operation: &'static str },
    ExecuteTool { operation: &'static str },
}

/// Export one projected run as an OTLP/JSON trace request.
pub fn export_run(
    run: &ProjectedRun,
    options: &ExportOptions,
) -> Result<ExportOutcome, ExportError> {
    let mut telemetry_spans: Vec<Value> = Vec::new();
    let mut imported_spans: Vec<Value> = Vec::new();
    let mut rejected_spans = 0usize;
    let mut rejection_reasons: Vec<String> = Vec::new();
    let mut payload_bytes = 0usize;
    let mut total_spans = 0usize;

    let mut sessions: Vec<(&String, &SpansData)> = run.spans.iter().collect();
    sessions.sort_by(|left, right| left.0.cmp(right.0));

    for (_session_id, spans_data) in sessions {
        for span in &spans_data.spans {
            if total_spans >= options.max_spans {
                rejected_spans += 1;
                rejection_reasons.push("max_spans".to_string());
                continue;
            }
            match convert_span(span, run, options) {
                Ok((scope, payload)) => {
                    let rendered = serde_json::to_string(&payload)
                        .map(|text| text.len())
                        .unwrap_or(usize::MAX);
                    if payload_bytes.saturating_add(rendered) > options.max_payload_bytes {
                        rejected_spans += 1;
                        rejection_reasons.push("max_payload_bytes".to_string());
                        continue;
                    }
                    payload_bytes = payload_bytes.saturating_add(rendered);
                    total_spans += 1;
                    match scope {
                        Scope::Telemetry => telemetry_spans.push(payload),
                        Scope::Imported => imported_spans.push(payload),
                    }
                }
                Err(reason) => {
                    rejected_spans += 1;
                    rejection_reasons.push(reason.to_string());
                }
            }
        }
    }

    let posture = if !imported_spans.is_empty() {
        ExportPosture::GenaiScope
    } else if !telemetry_spans.is_empty() {
        ExportPosture::MtlScope
    } else {
        ExportPosture::LocalOnly
    };
    let capability = if options.authority.is_some() || run.diagnostics.source == "import" {
        Capability::Imported
    } else {
        Capability::Passive
    };
    let telemetry_count = telemetry_spans.len();
    let genai_count = imported_spans.len();
    let mut scope_spans: Vec<Value> = Vec::new();
    if !telemetry_spans.is_empty() {
        scope_spans.push(json!({
            "scope": {"name": TELEMETRY_SCOPE, "version": SCOPE_VERSION},
            "spans": telemetry_spans,
        }));
    }
    if !imported_spans.is_empty() {
        scope_spans.push(json!({
            "scope": {"name": IMPORTED_SCOPE, "version": SCOPE_VERSION},
            "spans": imported_spans,
        }));
    }

    let payload = json!({
        "resourceSpans": [{
            "resource": {
                "attributes": resource_attributes(run, options, capability, posture),
            },
            "scopeSpans": scope_spans,
        }]
    });

    Ok(ExportOutcome {
        payload,
        otlp_spec_version: OTLP_SPEC_VERSION,
        posture,
        telemetry_spans: telemetry_count,
        genai_spans: genai_count,
        rejected_spans,
        rejection_reasons,
    })
}

fn resource_attributes(
    run: &ProjectedRun,
    options: &ExportOptions,
    capability: Capability,
    posture: ExportPosture,
) -> Vec<Value> {
    let imported = run.diagnostics.source == "import";
    let mut attrs = vec![
        otlp_string("service.name", SERVICE_NAME),
        otlp_string("service.version", env!("CARGO_PKG_VERSION")),
        otlp_string("telemetry.sdk.name", "mtagentlens"),
        otlp_string("telemetry.sdk.language", "rust"),
        otlp_string("telemetry.sdk.version", env!("CARGO_PKG_VERSION")),
        otlp_string("mtl.run.id", run.run_id.clone()),
        otlp_string("mtl.capability", capability.as_str()),
        otlp_string("mtl.schema.version", attributes::schema_version()),
        otlp_string("mtl.export.posture", posture.as_str()),
        otlp_string("mtl.source", options.source.clone()),
        otlp_bool("mtl.synthetic_ids", run.diagnostics.synthetic_ids),
        otlp_string(
            "mtl.trace.origin",
            if imported { "imported" } else { "synthetic" },
        ),
    ];
    if imported
        && !attrs
            .iter()
            .any(|attribute| attribute["key"] == "mtl.source")
    {
        attrs.push(otlp_string("mtl.source", "import"));
    }
    attrs
}

enum Scope {
    Telemetry,
    Imported,
}

fn convert_span(
    span: &Span,
    run: &ProjectedRun,
    options: &ExportOptions,
) -> Result<(Scope, Value), &'static str> {
    validate_hex_id(&span.trace_id, 32)?;
    validate_hex_id(&span.span_id, 16)?;
    let parent = match span.parent_span_id.as_deref() {
        Some(parent) => {
            validate_hex_id(parent, 16)?;
            Some(parent.to_string())
        }
        None => None,
    };
    if span.attributes.len() > MAX_ATTRIBUTES_PER_SPAN {
        return Err("too_many_attributes");
    }

    let kind_label = string_attribute(span, "mtl.span.kind").unwrap_or("unknown");
    let plan = genai_plan(span, kind_label, options);
    let execute_tool = matches!(plan, Some(GenaiPlan::ExecuteTool { .. }));
    let scope = if plan.is_some() {
        Scope::Imported
    } else {
        Scope::Telemetry
    };
    let (name, mut attributes) = match plan {
        Some(plan) => (
            genai_span_name(span, &plan),
            genai_attributes(span, run, options, &plan)?,
        ),
        None => (format!("mtl.{kind_label}"), passive_attributes(span, run)?),
    };

    let mut payload = Map::new();
    payload.insert("traceId".to_string(), Value::String(span.trace_id.clone()));
    payload.insert("spanId".to_string(), Value::String(span.span_id.clone()));
    if let Some(parent) = parent {
        payload.insert("parentSpanId".to_string(), Value::String(parent));
    }
    payload.insert("name".to_string(), Value::String(name));
    payload.insert(
        "kind".to_string(),
        Value::from(span_kind_value(&span.kind, execute_tool)),
    );
    payload.insert(
        "startTimeUnixNano".to_string(),
        Value::String(span.start_time_ns.to_string()),
    );
    if let Some(end) = span.end_time_ns {
        payload.insert(
            "endTimeUnixNano".to_string(),
            Value::String(end.to_string()),
        );
    }
    if let Some(observation_id) = span.mtl_observation_id.as_ref() {
        // Local provenance is first-class in the frozen model; mirror it as an
        // attribute so wire consumers can join back to the artifact.
        attributes.push(otlp_string("mtl.observation_id", observation_id.clone()));
    }
    payload.insert("attributes".to_string(), Value::Array(attributes));
    payload.insert("events".to_string(), Value::Array(span_events(span)?));
    // An open span must not claim OK: closure is required for a success state.
    let status = if span.open && span.status.code == "OK" {
        SpanStatus::unset()
    } else {
        span.status.clone()
    };
    payload.insert("status".to_string(), span_status(&status));
    Ok((scope, Value::Object(payload)))
}

fn validate_hex_id(value: &str, expected_len: usize) -> Result<(), &'static str> {
    if value.len() == expected_len && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else if expected_len == 32 {
        Err("invalid_trace_id")
    } else {
        Err("invalid_span_id")
    }
}

fn genai_plan(span: &Span, kind_label: &str, options: &ExportOptions) -> Option<GenaiPlan> {
    // Gate 2: config/import provider authority is supplied explicitly.
    options.authority.as_ref()?;
    // Gate 3: closed exchange only. An open span is never a GenAI span.
    if span.open || span.end_time_ns.is_none() {
        return None;
    }
    match kind_label {
        "request" => {
            // Gate 1: operation witnessed (projection records the provider
            // operation on the request span when the response exposed one).
            let witnessed = string_attribute(span, "gen_ai.operation.name")
                .or_else(|| string_attribute(span, "mtl.operation.name"))?;
            if witnessed.is_empty() {
                return None;
            }
            let protocol = string_attribute(span, "mtl.protocol.family")?;
            let operation = operation_for_protocol(protocol)?;
            Some(GenaiPlan::Inference { operation })
        }
        "tool_dispatched" => {
            let tool_name = string_attribute(span, "gen_ai.tool.name")?;
            if tool_name.is_empty() {
                return None;
            }
            Some(GenaiPlan::ExecuteTool {
                operation: "execute_tool",
            })
        }
        _ => None,
    }
}

fn operation_for_protocol(protocol: &str) -> Option<&'static str> {
    match protocol {
        "anthropic" | "openai_chat" | "openai_responses" => Some("chat"),
        "gemini" => Some("generate_content"),
        _ => None,
    }
}

fn genai_span_name(span: &Span, plan: &GenaiPlan) -> String {
    match plan {
        GenaiPlan::Inference { operation } => {
            match span
                .attributes
                .iter()
                .find(|attribute| attribute.key == "gen_ai.request.model")
                .and_then(|attribute| attribute.value.string_value.clone())
                .or_else(|| {
                    span.attributes
                        .iter()
                        .find(|attribute| attribute.key == "gen_ai.response.model")
                        .and_then(|attribute| attribute.value.string_value.clone())
                }) {
                Some(model) => format!("{operation} {model}"),
                None => operation.to_string(),
            }
        }
        GenaiPlan::ExecuteTool { operation } => match string_attribute(span, "gen_ai.tool.name") {
            Some(tool) => format!("{operation} {tool}"),
            None => operation.to_string(),
        },
    }
}

fn passive_attributes(span: &Span, run: &ProjectedRun) -> Result<Vec<Value>, &'static str> {
    let mut output = Vec::new();
    push_attr(&mut output, "mtl.trace.origin", origin_value(run))?;
    let mut translated: BTreeMap<&'static str, Value> = BTreeMap::new();
    for attribute in &span.attributes {
        match attribute.key.as_str() {
            // GenAI names are stripped from the passive scope, but their
            // witnessed values are preserved under local `mtl.*` keys.
            "gen_ai.request.model" => {
                if let Some(value) = attribute.value.string_value.clone() {
                    translated.insert("mtl.request.model", otlp_string("mtl.request.model", value));
                }
            }
            "gen_ai.response.model" => {
                if let Some(value) = attribute.value.string_value.clone() {
                    translated.insert(
                        "mtl.response.model",
                        otlp_string("mtl.response.model", value),
                    );
                }
            }
            "gen_ai.response.id" => {
                if let Some(value) = attribute.value.string_value.clone() {
                    translated.insert("mtl.response.id", otlp_string("mtl.response.id", value));
                }
            }
            "gen_ai.operation.name" => {
                if let Some(value) = attribute.value.string_value.clone() {
                    translated.insert(
                        "mtl.operation.name",
                        otlp_string("mtl.operation.name", value),
                    );
                }
            }
            "gen_ai.response.finish_reasons" => {
                translated.insert(
                    "mtl.finish_reasons",
                    otlp_string_array("mtl.finish_reasons", split_reasons(attribute)),
                );
            }
            "gen_ai.usage.input_tokens" => {
                translated.insert(
                    "mtl.usage.provider.input_tokens",
                    attribute.clone_into_otlp("mtl.usage.provider.input_tokens")?,
                );
            }
            "gen_ai.usage.output_tokens" => {
                translated.insert(
                    "mtl.usage.provider.output_tokens",
                    attribute.clone_into_otlp("mtl.usage.provider.output_tokens")?,
                );
            }
            "gen_ai.usage.cache_read.input_tokens" => {
                translated.insert(
                    "mtl.usage.provider.cache_read_input_tokens",
                    attribute.clone_into_otlp("mtl.usage.provider.cache_read_input_tokens")?,
                );
            }
            "gen_ai.usage.cache_write.input_tokens" => {
                translated.insert(
                    "mtl.usage.provider.cache_write_input_tokens",
                    attribute.clone_into_otlp("mtl.usage.provider.cache_write_input_tokens")?,
                );
            }
            "gen_ai.usage.reasoning.output_tokens" => {
                translated.insert(
                    "mtl.usage.provider.reasoning_tokens",
                    attribute.clone_into_otlp("mtl.usage.provider.reasoning_tokens")?,
                );
            }
            "gen_ai.tool.name" => {
                if let Some(value) = attribute.value.string_value.clone() {
                    translated.insert("mtl.tool.name", otlp_string("mtl.tool.name", value));
                }
            }
            "gen_ai.tool.call.id" => {
                if let Some(value) = attribute.value.string_value.clone() {
                    translated.insert("mtl.tool.call.id", otlp_string("mtl.tool.call.id", value));
                }
            }
            "gen_ai.conversation.id" => {
                // Native-only; local namespace keeps it without claiming GenAI.
                if let Some(value) = attribute.value.string_value.clone() {
                    translated.insert(
                        "mtl.conversation.id",
                        otlp_string("mtl.conversation.id", value),
                    );
                }
            }
            key if key.starts_with("gen_ai.") => {
                // Any other GenAI name has no local translation and must not
                // leak into the passive scope.
            }
            _ => {
                attributes::validate_emit_key(&attribute.key)
                    .map_err(|_| "unregistered_attribute")?;
                output.push(model_attribute_to_otlp(attribute));
            }
        }
    }
    for value in translated.into_values() {
        if let Some(key) = value["key"].as_str() {
            attributes::validate_emit_key(key).map_err(|_| "unregistered_attribute")?;
        }
        output.push(value);
    }
    output.push(otlp_string("mtl.provider.basis", "none"));
    Ok(output)
}

fn genai_attributes(
    span: &Span,
    run: &ProjectedRun,
    options: &ExportOptions,
    plan: &GenaiPlan,
) -> Result<Vec<Value>, &'static str> {
    let authority = options.authority.as_ref().ok_or("missing_authority")?;
    let mut output = Vec::new();
    push_attr(&mut output, "mtl.trace.origin", origin_value(run))?;
    push_attr(&mut output, "mtl.provider.basis", authority.basis.as_str())?;
    push_attr(
        &mut output,
        "mtl.span.kind",
        string_attribute(span, "mtl.span.kind").unwrap_or("unknown"),
    )?;

    let operation = match plan {
        GenaiPlan::Inference { operation } | GenaiPlan::ExecuteTool { operation } => *operation,
    };
    push_attr(&mut output, "gen_ai.operation.name", operation)?;
    push_attr(
        &mut output,
        "gen_ai.provider.name",
        authority.provider_name.as_str(),
    )?;

    for attribute in &span.attributes {
        match attribute.key.as_str() {
            "gen_ai.response.finish_reasons" => {
                output.push(otlp_string_array(
                    "gen_ai.response.finish_reasons",
                    split_reasons(attribute),
                ));
            }
            // Raw provider usage stays local; canonical usage is re-added below.
            key if key.starts_with("gen_ai.usage.") => {
                let local = match key {
                    "gen_ai.usage.input_tokens" => "mtl.usage.provider.input_tokens",
                    "gen_ai.usage.output_tokens" => "mtl.usage.provider.output_tokens",
                    "gen_ai.usage.cache_read.input_tokens" => {
                        "mtl.usage.provider.cache_read_input_tokens"
                    }
                    "gen_ai.usage.cache_write.input_tokens" => {
                        "mtl.usage.provider.cache_write_input_tokens"
                    }
                    "gen_ai.usage.reasoning.output_tokens" => "mtl.usage.provider.reasoning_tokens",
                    _ => continue,
                };
                output.push(attribute.clone_into_otlp(local)?);
            }
            "gen_ai.operation.name" => {
                // Replaced above with the semconv operation mapping.
            }
            key if key.starts_with("gen_ai.") => {
                attributes::validate_emit_key(key).map_err(|_| "unregistered_attribute")?;
                output.push(model_attribute_to_otlp(attribute));
            }
            _ => {
                attributes::validate_emit_key(&attribute.key)
                    .map_err(|_| "unregistered_attribute")?;
                output.push(model_attribute_to_otlp(attribute));
            }
        }
    }

    // Canonical token fields: only witnessed, only strictly positive.
    for (canonical_key, genai_key, local_provider_key) in [
        (
            "mtl.usage.canonical.input_tokens",
            "gen_ai.usage.input_tokens",
            "mtl.usage.provider.input_tokens",
        ),
        (
            "mtl.usage.canonical.output_tokens",
            "gen_ai.usage.output_tokens",
            "mtl.usage.provider.output_tokens",
        ),
    ] {
        if let Some(value) = integer_attribute(span, canonical_key)
            && value > 0
        {
            push_attr(&mut output, genai_key, value)?;
        }
        let _ = local_provider_key;
    }
    for (local_key, genai_key) in [
        (
            "mtl.usage.cache_read.input_tokens",
            "gen_ai.usage.cache_read.input_tokens",
        ),
        (
            "mtl.usage.cache_write.input_tokens",
            "gen_ai.usage.cache_write.input_tokens",
        ),
        (
            "mtl.usage.reasoning.output_tokens",
            "gen_ai.usage.reasoning.output_tokens",
        ),
    ] {
        if let Some(value) = integer_attribute(span, local_key)
            && value > 0
        {
            push_attr(&mut output, genai_key, value)?;
        }
    }

    for key in [
        "gen_ai.tool.name",
        "gen_ai.tool.call.id",
        "mcp.method.name",
        "jsonrpc.request.id",
        "rpc.jsonrpc.request_id",
    ] {
        if let Some(value) = attribute_value(span, key)
            && !output
                .iter()
                .any(|attribute| attribute["key"].as_str() == Some(key))
        {
            output.push(value);
        }
    }

    dedupe_attributes(&mut output);
    Ok(output)
}

fn origin_value(run: &ProjectedRun) -> &'static str {
    if run.diagnostics.source == "import" {
        "imported"
    } else {
        "synthetic"
    }
}

fn push_attr(
    output: &mut Vec<Value>,
    key: &str,
    value: impl IntoAttributeValue,
) -> Result<(), &'static str> {
    attributes::validate_emit_key(key).map_err(|_| "unregistered_attribute")?;
    output.push(value.into_attribute(key));
    Ok(())
}

fn dedupe_attributes(output: &mut Vec<Value>) {
    let mut seen = BTreeSet::new();
    output.retain(|attribute| {
        attribute["key"]
            .as_str()
            .map(|key| seen.insert(key.to_string()))
            .unwrap_or(false)
    });
}

fn split_reasons(attribute: &Attribute) -> Vec<String> {
    attribute
        .value
        .string_value
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(str::to_string)
        .collect()
}

fn string_attribute<'a>(span: &'a Span, key: &str) -> Option<&'a str> {
    span.attributes
        .iter()
        .find(|attribute| attribute.key == key)
        .and_then(|attribute| attribute.value.string_value.as_deref())
}

fn integer_attribute(span: &Span, key: &str) -> Option<u64> {
    span.attributes
        .iter()
        .find(|attribute| attribute.key == key)
        .and_then(|attribute| attribute.value.int_value.as_deref())
        .and_then(|value| value.parse().ok())
}

fn attribute_value(span: &Span, key: &str) -> Option<Value> {
    span.attributes
        .iter()
        .find(|attribute| attribute.key == key)
        .map(model_attribute_to_otlp)
}

fn span_kind_value(kind: &str, execute_tool: bool) -> i64 {
    if execute_tool {
        return SPAN_KIND_INTERNAL;
    }
    match kind {
        "INTERNAL" => SPAN_KIND_INTERNAL,
        "SERVER" => SPAN_KIND_SERVER,
        "CLIENT" => SPAN_KIND_CLIENT,
        "PRODUCER" => SPAN_KIND_PRODUCER,
        "CONSUMER" => SPAN_KIND_CONSUMER,
        _ => SPAN_KIND_INTERNAL,
    }
}

fn span_status(status: &SpanStatus) -> Value {
    let code = match status.code.as_str() {
        "OK" => STATUS_OK,
        "ERROR" => STATUS_ERROR,
        _ => STATUS_UNSET,
    };
    let mut payload = Map::new();
    payload.insert("code".to_string(), Value::from(code));
    if let Some(message) = status.message.as_ref() {
        payload.insert("message".to_string(), Value::String(message.clone()));
    }
    Value::Object(payload)
}

fn span_events(span: &Span) -> Result<Vec<Value>, &'static str> {
    span.events
        .iter()
        .map(span_event)
        .collect::<Result<Vec<_>, _>>()
}

fn span_event(event: &SpanEvent) -> Result<Value, &'static str> {
    let mut attributes = Vec::new();
    for attribute in &event.attributes {
        attributes::validate_emit_key(&attribute.key).map_err(|_| "unregistered_attribute")?;
        attributes.push(model_attribute_to_otlp(attribute));
    }
    Ok(json!({
        "name": event.name,
        "timeUnixNano": event.time_ns.to_string(),
        "attributes": attributes,
    }))
}

fn model_attribute_to_otlp(attribute: &Attribute) -> Value {
    let value = if let Some(text) = attribute.value.string_value.as_ref() {
        json!({"stringValue": text})
    } else if let Some(number) = attribute.value.int_value.as_ref() {
        json!({"intValue": number})
    } else if let Some(number) = attribute.value.double_value {
        json!({"doubleValue": number})
    } else if let Some(flag) = attribute.value.bool_value {
        json!({"boolValue": flag})
    } else {
        json!({"stringValue": ""})
    };
    json!({"key": attribute.key, "value": value})
}

trait IntoAttributeValue {
    fn into_attribute(self, key: &str) -> Value;
}

impl IntoAttributeValue for &str {
    fn into_attribute(self, key: &str) -> Value {
        otlp_string(key, self)
    }
}

impl IntoAttributeValue for String {
    fn into_attribute(self, key: &str) -> Value {
        otlp_string(key, self)
    }
}

impl IntoAttributeValue for u64 {
    fn into_attribute(self, key: &str) -> Value {
        otlp_int(key, self)
    }
}

fn otlp_string(key: &str, value: impl Into<String>) -> Value {
    json!({"key": key, "value": {"stringValue": value.into()}})
}

fn otlp_int(key: &str, value: u64) -> Value {
    // OTLP/JSON int64 values are decimal strings.
    json!({"key": key, "value": {"intValue": value.to_string()}})
}

fn otlp_bool(key: &str, value: bool) -> Value {
    json!({"key": key, "value": {"boolValue": value}})
}

fn otlp_string_array(key: &str, values: Vec<String>) -> Value {
    let values: Vec<Value> = values
        .into_iter()
        .map(|value| json!({"stringValue": value}))
        .collect();
    json!({"key": key, "value": {"arrayValue": {"values": values}}})
}

impl Attribute {
    /// Re-key a model attribute for the passive namespace, keeping its type.
    fn clone_into_otlp(&self, key: &str) -> Result<Value, &'static str> {
        attributes::validate_emit_key(key).map_err(|_| "unregistered_attribute")?;
        Ok(json!({"key": key, "value": model_attribute_to_otlp(self)["value"].clone()}))
    }
}

// ── importer ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    NotOtlp(&'static str),
    PayloadTooLarge { limit: usize, actual: usize },
    TooManySpans { limit: usize, actual: usize },
    InvalidJson(String),
    Io(String),
    Invalid(String),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotOtlp(reason) => write!(formatter, "payload is not OTLP/JSON traces: {reason}"),
            Self::PayloadTooLarge { limit, actual } => write!(
                formatter,
                "OTLP payload exceeds the bound ({actual} > {limit} bytes)"
            ),
            Self::TooManySpans { limit, actual } => {
                write!(
                    formatter,
                    "OTLP payload has too many spans ({actual} > {limit})"
                )
            }
            Self::InvalidJson(message) => write!(formatter, "OTLP/JSON is invalid: {message}"),
            Self::Io(message) => write!(formatter, "cannot read OTLP payload: {message}"),
            Self::Invalid(message) => write!(formatter, "OTLP payload is invalid: {message}"),
        }
    }
}

impl std::error::Error for ImportError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOptions {
    pub run_id: Option<String>,
    /// Native scope name of the source, for `mtl.import.source`.
    pub source_name: String,
    pub max_bytes: usize,
    pub max_spans: usize,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            run_id: None,
            source_name: "otlp".to_string(),
            max_bytes: DEFAULT_MAX_IMPORT_BYTES,
            max_spans: DEFAULT_MAX_IMPORT_SPANS,
        }
    }
}

/// Imported telemetry. `sessions` and `spans` are the same shapes the sessions
/// API serves, so the projection remains the single DTO.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportResult {
    pub run_id: String,
    pub sessions: Vec<SessionSummary>,
    pub spans: HashMap<String, SpansData>,
    pub span_count: usize,
    pub diagnostics: Diagnostics,
    /// Every producing scope name encountered (preserved, never rewritten).
    pub scopes: BTreeSet<String>,
}

impl ImportResult {
    /// Projection-compatible view. Imported data has no artifact rows; its
    /// authority lives in the spans/sessions it carried.
    pub fn as_projected_run(&self) -> ProjectedRun {
        ProjectedRun {
            run_id: self.run_id.clone(),
            sessions: self.sessions.clone(),
            trajectories: HashMap::new(),
            stats: HashMap::new(),
            inspectors: HashMap::new(),
            spans: self.spans.clone(),
            diagnostics: self.diagnostics.clone(),
        }
    }
}

pub fn import_traces_file(
    path: &Path,
    options: &ImportOptions,
) -> Result<ImportResult, ImportError> {
    let bytes = std::fs::read(path).map_err(|error| ImportError::Io(error.to_string()))?;
    import_traces_json(&bytes, options)
}

pub fn import_traces_json(
    bytes: &[u8],
    options: &ImportOptions,
) -> Result<ImportResult, ImportError> {
    let effective_limit = options.max_bytes.min(DEFAULT_MAX_IMPORT_BYTES);
    if bytes.len() > effective_limit {
        return Err(ImportError::PayloadTooLarge {
            limit: effective_limit,
            actual: bytes.len(),
        });
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| ImportError::InvalidJson(error.to_string()))?;
    import_traces_value(&value, options)
}

pub fn import_traces_value(
    value: &Value,
    options: &ImportOptions,
) -> Result<ImportResult, ImportError> {
    let resource_spans = value
        .get("resourceSpans")
        .and_then(Value::as_array)
        .ok_or(ImportError::NotOtlp("missing resourceSpans array"))?;
    if resource_spans.is_empty() {
        return Err(ImportError::NotOtlp("resourceSpans is empty"));
    }

    let mut total_spans = 0usize;
    for resource in resource_spans {
        if let Some(scopes) = resource.get("scopeSpans").and_then(Value::as_array) {
            for scope in scopes {
                total_spans += scope
                    .get("spans")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0);
            }
        }
    }
    if total_spans > options.max_spans {
        return Err(ImportError::TooManySpans {
            limit: options.max_spans,
            actual: total_spans,
        });
    }

    let mut run_id = options.run_id.clone();
    let mut by_session: BTreeMap<String, Vec<Span>> = BTreeMap::new();
    let mut session_trace: HashMap<String, String> = HashMap::new();
    let mut scopes = BTreeSet::new();
    let mut span_count = 0usize;

    for resource in resource_spans {
        let resource_attributes = attributes_by_key(resource.get("resource"));
        if run_id.is_none() {
            run_id = resource_attributes
                .get("mtl.run.id")
                .and_then(string_from_otlp);
        }
        let resource_session = resource_attributes
            .get("mtl.session.id")
            .and_then(string_from_otlp);
        let Some(scope_spans) = resource.get("scopeSpans").and_then(Value::as_array) else {
            continue;
        };
        for scope in scope_spans {
            let scope_name = scope
                .get("scope")
                .and_then(|scope| scope.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            scopes.insert(scope_name.clone());
            let Some(spans) = scope.get("spans").and_then(Value::as_array) else {
                continue;
            };
            for raw in spans {
                let span = import_span(
                    raw,
                    &scope_name,
                    &options.source_name,
                    resource_session.as_deref(),
                )?;
                let session_id = span_session_id(&span);
                session_trace
                    .entry(session_id.clone())
                    .or_insert_with(|| span.trace_id.clone());
                by_session.entry(session_id).or_default().push(span);
                span_count += 1;
            }
        }
    }

    let run_id = run_id.unwrap_or_else(|| "import".to_string());
    let mut sessions = Vec::new();
    let mut spans = HashMap::new();
    let mut diagnostics = Diagnostics {
        source: "import".to_string(),
        synthetic_ids: false,
        pairing: "unavailable".to_string(),
        ..Diagnostics::default()
    };
    for (session_id, session_spans) in by_session {
        let session = summarize_imported_session(&run_id, &session_id, &session_spans);
        diagnostics.requests_total += session.requests;
        diagnostics.tools_dispatched += session.tool_calls;
        diagnostics.open_spans += session_spans.iter().filter(|span| span.open).count() as u64;
        sessions.push(session);
        let trace_id = session_trace
            .get(&session_id)
            .cloned()
            .unwrap_or_else(|| format!("import:{}", session_id));
        spans.insert(
            session_id.clone(),
            SpansData {
                trace_id,
                spans: session_spans,
            },
        );
    }
    sessions.sort_by(|left, right| {
        right
            .started_at_ns
            .unwrap_or(0)
            .cmp(&left.started_at_ns.unwrap_or(0))
    });
    diagnostics.window_start_ns = sessions.iter().filter_map(|s| s.started_at_ns).min();
    diagnostics.window_end_ns = sessions.iter().filter_map(|s| s.ended_at_ns).max();

    Ok(ImportResult {
        run_id,
        sessions,
        spans,
        span_count,
        diagnostics,
        scopes,
    })
}

fn attributes_by_key(resource: Option<&Value>) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    if let Some(attributes) = resource
        .and_then(|resource| resource.get("attributes"))
        .and_then(Value::as_array)
    {
        for attribute in attributes {
            if let (Some(key), Some(value)) = (
                attribute.get("key").and_then(Value::as_str),
                attribute.get("value"),
            ) {
                map.insert(key.to_string(), value.clone());
            }
        }
    }
    map
}

fn string_from_otlp(value: &Value) -> Option<String> {
    value
        .get("stringValue")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn import_span(
    raw: &Value,
    scope_name: &str,
    source_name: &str,
    resource_session: Option<&str>,
) -> Result<Span, ImportError> {
    let trace_id = raw
        .get("traceId")
        .and_then(Value::as_str)
        .ok_or(ImportError::Invalid("span.traceId is required".to_string()))?;
    validate_hex_id(trace_id, 32).map_err(|reason| ImportError::Invalid(reason.to_string()))?;
    let span_id = raw
        .get("spanId")
        .and_then(Value::as_str)
        .ok_or(ImportError::Invalid("span.spanId is required".to_string()))?;
    validate_hex_id(span_id, 16).map_err(|reason| ImportError::Invalid(reason.to_string()))?;
    let name = raw
        .get("name")
        .and_then(Value::as_str)
        .ok_or(ImportError::Invalid("span.name is required".to_string()))?;
    let start_time_ns = parse_nanos(raw.get("startTimeUnixNano")).ok_or(ImportError::Invalid(
        "span.startTimeUnixNano is required".to_string(),
    ))?;
    let end_time_ns = parse_nanos(raw.get("endTimeUnixNano"));
    let parent_span_id = raw
        .get("parentSpanId")
        .and_then(Value::as_str)
        .filter(|parent| !parent.is_empty())
        .map(str::to_string);
    if let Some(parent) = parent_span_id.as_deref() {
        validate_hex_id(parent, 16).map_err(|reason| ImportError::Invalid(reason.to_string()))?;
    }
    let kind = match raw.get("kind").and_then(Value::as_i64) {
        Some(SPAN_KIND_SERVER) => "SERVER",
        Some(SPAN_KIND_CLIENT) => "CLIENT",
        Some(SPAN_KIND_PRODUCER) => "PRODUCER",
        Some(SPAN_KIND_CONSUMER) => "CONSUMER",
        _ => "INTERNAL",
    };
    let status = raw.get("status");
    let status_code = status
        .and_then(|status| status.get("code"))
        .and_then(Value::as_i64);
    let status_message = status
        .and_then(|status| status.get("message"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let span_status = match status_code {
        Some(STATUS_OK) => SpanStatus::ok(),
        Some(STATUS_ERROR) => SpanStatus::error(status_message),
        _ => SpanStatus::unset(),
    };
    let mut attributes = import_attributes(raw.get("attributes"))?;
    attributes.push(Attribute::string("mtl.import.scope", scope_name));
    attributes.push(Attribute::string("mtl.import.source", source_name));
    attributes.push(Attribute::string("mtl.trace.origin", "imported"));
    if let Some(session) = resource_session
        && !attributes
            .iter()
            .any(|attribute| attribute.key == "mtl.session.id")
    {
        attributes.push(Attribute::string("mtl.session.id", session));
    }
    let events = import_events(raw.get("events"))?;
    let kind_label = attributes
        .iter()
        .find(|attribute| attribute.key == "mtl.span.kind")
        .and_then(|attribute| attribute.value.string_value.as_deref())
        .unwrap_or("unknown");
    Ok(Span {
        trace_id: trace_id.to_string(),
        span_id: span_id.to_string(),
        parent_span_id,
        name: name.to_string(),
        kind: kind.to_string(),
        semantic_kind: semantic_kind_for(kind_label).to_string(),
        start_time_ns,
        end_time_ns,
        duration_ms: end_time_ns
            .and_then(|end| end.checked_sub(start_time_ns).map(|ns| ns / 1_000_000)),
        status: span_status,
        attributes,
        events,
        mtl_observation_id: None,
        open: end_time_ns.is_none(),
    })
}

fn parse_nanos(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::String(text) => text.parse().ok(),
        Value::Number(number) => number.as_u64(),
        _ => None,
    }
}

fn import_events(events: Option<&Value>) -> Result<Vec<SpanEvent>, ImportError> {
    let Some(events) = events.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut imported = Vec::new();
    for event in events {
        let Some(name) = event.get("name").and_then(Value::as_str) else {
            continue;
        };
        let time_ns = parse_nanos(event.get("timeUnixNano")).unwrap_or(0);
        imported.push(SpanEvent {
            name: name.to_string(),
            time_ns,
            attributes: import_attributes(event.get("attributes"))?,
        });
    }
    Ok(imported)
}

fn import_attributes(attributes: Option<&Value>) -> Result<Vec<Attribute>, ImportError> {
    let Some(attributes) = attributes.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    if attributes.len() > MAX_ATTRIBUTES_PER_SPAN {
        return Err(ImportError::Invalid(format!(
            "span has more than {MAX_ATTRIBUTES_PER_SPAN} attributes"
        )));
    }
    let mut imported = Vec::new();
    for attribute in attributes {
        let Some(key) = attribute.get("key").and_then(Value::as_str) else {
            continue;
        };
        let Some(value) = attribute.get("value") else {
            continue;
        };
        imported.push(Attribute {
            key: key.to_string(),
            value: otlp_value_to_model(value),
        });
    }
    Ok(imported)
}

fn otlp_value_to_model(value: &Value) -> AttributeValue {
    if let Some(text) = value.get("stringValue").and_then(Value::as_str) {
        return AttributeValue {
            string_value: Some(text.to_string()),
            ..AttributeValue::default()
        };
    }
    if let Some(number) = value.get("intValue") {
        let text = match number {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            _ => String::new(),
        };
        return AttributeValue {
            int_value: Some(text),
            ..AttributeValue::default()
        };
    }
    if let Some(number) = value.get("doubleValue").and_then(Value::as_f64) {
        return AttributeValue {
            double_value: Some(number),
            ..AttributeValue::default()
        };
    }
    if let Some(flag) = value.get("boolValue").and_then(Value::as_bool) {
        return AttributeValue {
            bool_value: Some(flag),
            ..AttributeValue::default()
        };
    }
    if let Some(values) = value
        .get("arrayValue")
        .and_then(|array| array.get("values"))
        .and_then(Value::as_array)
    {
        // The frozen model attribute shape has no arrayValue; join string
        // arrays for local display. The exporter re-normalizes string[] back to
        // arrayValue on the wire, so exported round-trips keep array shape.
        let joined = values
            .iter()
            .filter_map(|item| item.get("stringValue").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(",");
        return AttributeValue {
            string_value: Some(joined),
            ..AttributeValue::default()
        };
    }
    AttributeValue::default()
}

fn span_session_id(span: &Span) -> String {
    span.attributes
        .iter()
        .find(|attribute| attribute.key == "mtl.session.id")
        .and_then(|attribute| attribute.value.string_value.clone())
        .unwrap_or_else(|| "import:run".to_string())
}

fn summarize_imported_session(run_id: &str, session_id: &str, spans: &[Span]) -> SessionSummary {
    let mut started_at_ns = None;
    let mut ended_at_ns = None;
    let mut requests = 0u64;
    let mut tool_calls = 0u64;
    let mut errors = 0u64;
    let mut input_tokens = None;
    let mut output_tokens = None;
    let mut cache_read = None;
    let mut cache_write = None;
    let mut model = None;
    let mut provider_authority = false;

    for span in spans {
        started_at_ns = Some(started_at_ns.map_or(span.start_time_ns, |start: u64| {
            start.min(span.start_time_ns)
        }));
        ended_at_ns = Some(ended_at_ns.map_or(span.start_time_ns, |end: u64| {
            end.max(span.end_time_ns.unwrap_or(span.start_time_ns))
        }));
        if span.status.code == "ERROR" {
            errors += 1;
        }
        let operation = string_attr(span, "gen_ai.operation.name");
        match operation.as_deref() {
            Some("chat" | "generate_content") => requests += 1,
            Some("execute_tool") => tool_calls += 1,
            _ => {}
        }
        if string_attr(span, "gen_ai.provider.name").is_some() {
            provider_authority = true;
        }
        if model.is_none() {
            model = string_attr(span, "gen_ai.response.model")
                .or_else(|| string_attr(span, "gen_ai.request.model"));
        }
        input_tokens = sum_witnessed(input_tokens, int_attr(span, "gen_ai.usage.input_tokens"));
        output_tokens = sum_witnessed(output_tokens, int_attr(span, "gen_ai.usage.output_tokens"));
        cache_read = sum_witnessed(
            cache_read,
            int_attr(span, "gen_ai.usage.cache_read.input_tokens"),
        );
        cache_write = sum_witnessed(
            cache_write,
            int_attr(span, "gen_ai.usage.cache_write.input_tokens"),
        );
    }

    let wall_ms = started_at_ns
        .zip(ended_at_ns)
        .and_then(|(start, end)| end.checked_sub(start).map(|ns| ns / 1_000_000));
    let memory_reads = spans
        .iter()
        .filter(|span| span.semantic_kind == "memory_read")
        .count() as u64;
    let memory_writes = spans
        .iter()
        .filter(|span| span.semantic_kind == "memory_write")
        .count() as u64;
    let reasoning_chars = spans
        .iter()
        .filter_map(|span| int_attr(span, "mtl.reasoning.chars"))
        .sum();
    let reasoning_requests = spans
        .iter()
        .filter(|span| int_attr(span, "mtl.reasoning.chars").is_some())
        .count() as u64;
    let reasoning_tokens = spans
        .iter()
        .filter_map(|span| int_attr(span, "mtl.reasoning.tokens"))
        .sum();
    let memory_targets = spans
        .iter()
        .filter_map(|span| string_attr(span, "mtl.memory.target_digest"))
        .collect::<std::collections::BTreeSet<_>>()
        .len() as u64;
    SessionSummary {
        session_id: session_id.to_string(),
        run_id: run_id.to_string(),
        derivation: "import".to_string(),
        profile: if provider_authority { "S2" } else { "S1" }.to_string(),
        agent: None,
        root_pid: None,
        root_start_ns: None,
        started_at_ns,
        ended_at_ns,
        wall_ms,
        status: if errors > 0 { "error" } else { "observed" }.to_string(),
        requests,
        llm_ms: None,
        tool_sum_ms: None,
        ttft_avg_ms: None,
        ttft_requests: 0,
        pairing: "unavailable".to_string(),
        spans: spans.len() as u64,
        input_tokens,
        output_tokens,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        model,
        tool_calls,
        errors,
        processes: 0,
        files: 0,
        network: 0,
        memory_reads,
        memory_writes,
        memory_targets,
        reasoning_chars,
        reasoning_requests,
        reasoning_tokens,
        // Imported OTLP spans are not priced here: attribution requires the
        // local request/usage witnesses the projection has, and imported data
        // must not be silently billed.
        cost_micros: None,
        cost_currency: None,
        cost_kind: None,
        cost_price_version: None,
    }
}

fn string_attr(span: &Span, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|attribute| attribute.key == key)
        .and_then(|attribute| attribute.value.string_value.clone())
}

fn int_attr(span: &Span, key: &str) -> Option<u64> {
    span.attributes
        .iter()
        .find(|attribute| attribute.key == key)
        .and_then(|attribute| attribute.value.int_value.as_deref())
        .and_then(|value| value.parse().ok())
}

fn sum_witnessed(total: Option<u64>, value: Option<u64>) -> Option<u64> {
    match (total, value) {
        (Some(left), Some(right)) => Some(left.saturating_add(right)),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::model::{AgentIdentity, InspectorRow, StatsData, TrajectoryRow};

    fn attr(key: &str, value: &str) -> Attribute {
        Attribute::string(key, value)
    }

    fn synthetic_span(
        session_id: &str,
        span_id: &str,
        trace_id: &str,
        kind: &str,
        name: &str,
        closed: bool,
        extra: Vec<Attribute>,
    ) -> Span {
        let mut attributes = vec![
            attr("mtl.span.kind", kind),
            attr("mtl.run.id", "run-1"),
            attr("mtl.session.id", session_id),
            attr("mtl.profile", "S1"),
            Attribute::bool("mtl.synthetic_ids", true),
        ];
        attributes.extend(extra);
        Span {
            trace_id: trace_id.to_string(),
            span_id: span_id.to_string(),
            parent_span_id: None,
            name: name.to_string(),
            kind: "CLIENT".to_string(),
            semantic_kind: semantic_kind_for(kind).to_string(),
            start_time_ns: 1_000,
            end_time_ns: if closed { Some(2_000) } else { None },
            duration_ms: if closed { Some(1) } else { None },
            status: SpanStatus::ok(),
            attributes,
            events: Vec::new(),
            mtl_observation_id: Some("obs-1-0".to_string()),
            open: !closed,
        }
    }

    fn synthetic_run(spans: Vec<Span>, source: &str) -> ProjectedRun {
        let session_id = "s-100-1000";
        let trace_id = spans
            .first()
            .map(|span| span.trace_id.clone())
            .unwrap_or_else(|| "0".repeat(32));
        ProjectedRun {
            run_id: "run-1".to_string(),
            sessions: vec![SessionSummary {
                session_id: session_id.to_string(),
                run_id: "run-1".to_string(),
                derivation: "agent_root".to_string(),
                profile: "S1".to_string(),
                agent: Some(AgentIdentity {
                    id: "claude_code".to_string(),
                    name: "Claude Code".to_string(),
                    basis: "own_exec".to_string(),
                }),
                root_pid: Some(100),
                root_start_ns: Some(1_000),
                started_at_ns: Some(1_000),
                ended_at_ns: Some(2_000),
                wall_ms: Some(1),
                status: "completed".to_string(),
                requests: 1,
                llm_ms: Some(1),
                tool_sum_ms: None,
                ttft_avg_ms: None,
                ttft_requests: 0,
                pairing: "paired".to_string(),
                spans: spans.len() as u64,
                input_tokens: Some(1_200),
                output_tokens: Some(340),
                cache_read_tokens: Some(200),
                cache_write_tokens: None,
                model: Some("claude-opus-5-5".to_string()),
                tool_calls: 1,
                errors: 0,
                processes: 2,
                files: 1,
                network: 1,
                memory_reads: 0,
                memory_writes: 0,
                memory_targets: 0,
                reasoning_chars: 0,
                reasoning_requests: 0,
                reasoning_tokens: 0,
                cost_micros: None,
                cost_currency: None,
                cost_kind: None,
                cost_price_version: None,
            }],
            trajectories: HashMap::<String, Vec<TrajectoryRow>>::new(),
            stats: HashMap::<String, StatsData>::new(),
            inspectors: HashMap::<String, Vec<InspectorRow>>::new(),
            spans: {
                let mut map = HashMap::new();
                map.insert(session_id.to_string(), SpansData { trace_id, spans });
                map
            },
            diagnostics: Diagnostics {
                source: source.to_string(),
                ..Diagnostics::default()
            },
        }
    }

    fn inference_span() -> Span {
        synthetic_span(
            "s-100-1000",
            "0123456789abcdef",
            "0123456789abcdef0123456789abcdef",
            "request",
            "request",
            true,
            vec![
                attr("mtl.protocol.family", "anthropic"),
                attr("gen_ai.operation.name", "generate"),
                attr("gen_ai.request.model", "claude-opus-5-5"),
                attr("gen_ai.response.model", "claude-opus-5-5"),
                attr("gen_ai.response.id", "msg-1"),
                attr("gen_ai.response.finish_reasons", "end_turn"),
                Attribute::int("gen_ai.usage.input_tokens", 1_200),
                Attribute::int("gen_ai.usage.output_tokens", 340),
                Attribute::int("mtl.usage.canonical.input_tokens", 1_400),
                Attribute::int("mtl.usage.canonical.output_tokens", 340),
                Attribute::int("mtl.usage.cache_read.input_tokens", 200),
            ],
        )
    }

    fn authority() -> ExportAuthority {
        ExportAuthority::new("anthropic", ProviderBasis::Import).expect("known provider")
    }

    fn find_span<'a>(payload: &'a Value, scope: &str) -> &'a Value {
        payload["resourceSpans"][0]["scopeSpans"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["scope"]["name"].as_str() == Some(scope))
            .and_then(|entry| entry["spans"].as_array())
            .and_then(|spans| spans.first())
            .expect("span in scope")
    }

    fn attribute_of<'a>(span: &'a Value, key: &str) -> Option<&'a Value> {
        span["attributes"]
            .as_array()?
            .iter()
            .find(|attribute| attribute["key"].as_str() == Some(key))
            .map(|attribute| &attribute["value"])
    }

    fn fixture_path(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/otlp")
            .join(name)
    }

    fn tool_dispatch_span() -> Span {
        synthetic_span(
            "s-100-1000",
            "1111111111111111",
            "0123456789abcdef0123456789abcdef",
            "tool_dispatched",
            "Bash",
            true,
            vec![
                attr("mtl.protocol.family", "mcp"),
                attr("gen_ai.tool.name", "Bash"),
                attr("mcp.method.name", "tools/call"),
                attr("jsonrpc.request.id", "7"),
                attr("rpc.jsonrpc.request_id", "7"),
                attr("mtl.link.basis", "args_digest"),
                attr("mtl.link.tool_pairing", "args_digest"),
            ],
        )
    }

    fn fixture_run() -> ProjectedRun {
        let mut session = synthetic_span(
            "s-100-1000",
            "9999999999999999",
            "0123456789abcdef0123456789abcdef",
            "session",
            "Claude Code · session",
            true,
            vec![attr("mtl.session.derivation", "agent_root")],
        );
        session.kind = "INTERNAL".to_string();
        let mut process = synthetic_span(
            "s-100-1000",
            "2222222222222222",
            "0123456789abcdef0123456789abcdef",
            "process",
            "claude",
            false,
            vec![
                Attribute::int("process.pid", 4_001),
                attr("process.executable.name", "claude"),
                attr("mtl.link.basis", "pid_ancestry"),
            ],
        );
        process.parent_span_id = Some("9999999999999999".to_string());
        let mut request = inference_span();
        request.span_id = "3333333333333333".to_string();
        request.parent_span_id = Some("2222222222222222".to_string());
        request.name = "claude-opus-5-5 · anthropic".to_string();
        request.mtl_observation_id = Some("obs-3-0".to_string());
        request
            .attributes
            .push(attr("mtl.link.basis", "pid_process"));
        request.attributes.push(attr("mtl.pairing", "paired"));
        let mut proposal = synthetic_span(
            "s-100-1000",
            "4444444444444444",
            "0123456789abcdef0123456789abcdef",
            "tool_proposed",
            "Bash",
            false,
            vec![
                attr("mtl.link.basis", "request_paired"),
                attr("gen_ai.tool.name", "Bash"),
                attr("gen_ai.tool.call.id", "toolu_fixture"),
            ],
        );
        proposal.parent_span_id = Some("3333333333333333".to_string());
        let mut dispatch = tool_dispatch_span();
        dispatch.parent_span_id = Some("4444444444444444".to_string());
        let spans = vec![session, process, request, proposal, dispatch];
        let mut run = synthetic_run(spans, "events_artifact");
        run.sessions[0].spans = 5;
        run.diagnostics.pairing = "paired".to_string();
        run
    }

    #[test]
    fn export_matches_committed_genai_fixture() {
        let run = fixture_run();
        let options = ExportOptions {
            authority: Some(authority()),
            source: "artifact".to_string(),
            ..ExportOptions::default()
        };
        let outcome = export_run(&run, &options).expect("exports");
        assert_eq!(outcome.rejected_spans, 0);
        assert_eq!(outcome.genai_spans, 2, "inference + execute_tool");
        assert_eq!(outcome.telemetry_spans, 3, "session + process + proposal");
        assert_eq!(outcome.posture, ExportPosture::GenaiScope);
        let path = fixture_path("traces_export_genai.json");
        if std::env::var("MTL_UPDATE_OTLP_FIXTURES").is_ok() {
            let rendered = serde_json::to_string_pretty(&outcome.payload).unwrap();
            std::fs::write(&path, rendered + "\n").unwrap();
        }
        let expected: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("genai fixture")).unwrap();
        assert_eq!(
            outcome.payload, expected,
            "export shape drifted; regenerate with MTL_UPDATE_OTLP_FIXTURES=1"
        );
    }

    #[test]
    fn export_matches_committed_passive_fixture() {
        let run = fixture_run();
        let options = ExportOptions {
            authority: None,
            source: "artifact".to_string(),
            ..ExportOptions::default()
        };
        let outcome = export_run(&run, &options).expect("exports");
        assert_eq!(outcome.genai_spans, 0);
        assert_eq!(outcome.telemetry_spans, 5);
        assert_eq!(outcome.posture, ExportPosture::MtlScope);
        let path = fixture_path("traces_export_passive.json");
        if std::env::var("MTL_UPDATE_OTLP_FIXTURES").is_ok() {
            let rendered = serde_json::to_string_pretty(&outcome.payload).unwrap();
            std::fs::write(&path, rendered + "\n").unwrap();
        }
        let expected: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("passive fixture"))
                .unwrap();
        assert_eq!(outcome.payload, expected);
    }

    #[test]
    fn committed_genai_fixture_imports_with_both_scopes_preserved() {
        let imported = import_traces_file(
            &fixture_path("traces_export_genai.json"),
            &ImportOptions::default(),
        )
        .expect("genai fixture");
        assert_eq!(OTLP_SPEC_VERSION, "1.11.1");
        assert_eq!(imported.run_id, "run-1");
        assert_eq!(imported.span_count, 5, "every exported span is importable");
        assert_eq!(
            imported.scopes.iter().cloned().collect::<Vec<_>>(),
            vec![IMPORTED_SCOPE.to_string(), TELEMETRY_SCOPE.to_string()]
        );
        let session = &imported.spans["s-100-1000"];
        assert_eq!(session.trace_id, "0123456789abcdef0123456789abcdef");
        assert_eq!(session.spans.len(), 5);
        assert!(imported.diagnostics.source == "import");
    }

    #[test]
    fn export_gate_positive_emits_genai_scope_with_required_fields() {
        let run = synthetic_run(vec![inference_span()], "events_artifact");
        let options = ExportOptions {
            authority: Some(authority()),
            ..ExportOptions::default()
        };
        let outcome = export_run(&run, &options).expect("exports");
        assert_eq!(outcome.posture, ExportPosture::GenaiScope);
        assert_eq!(outcome.genai_spans, 1);
        assert_eq!(outcome.telemetry_spans, 0);
        assert_eq!(outcome.rejected_spans, 0);
        assert_eq!(outcome.http_response_body(), json!({}));

        let span = find_span(&outcome.payload, IMPORTED_SCOPE);
        assert_eq!(span["name"], "chat claude-opus-5-5");
        assert_eq!(span["kind"], 3, "OTLP enum is an integer");
        assert_eq!(span["traceId"], "0123456789abcdef0123456789abcdef");
        assert_eq!(
            attribute_of(span, "gen_ai.operation.name").unwrap(),
            &json!({"stringValue": "chat"})
        );
        assert_eq!(
            attribute_of(span, "gen_ai.provider.name").unwrap(),
            &json!({"stringValue": "anthropic"})
        );
        assert_eq!(
            attribute_of(span, "mtl.provider.basis").unwrap(),
            &json!({"stringValue": "import"})
        );
        // finish_reasons is an array, never a comma string.
        assert_eq!(
            attribute_of(span, "gen_ai.response.finish_reasons").unwrap(),
            &json!({"arrayValue": {"values": [{"stringValue": "end_turn"}]}})
        );
        // canonical tokens, but not the raw projection token values.
        assert_eq!(
            attribute_of(span, "gen_ai.usage.input_tokens").unwrap(),
            &json!({"intValue": "1400"})
        );
        assert_eq!(
            attribute_of(span, "gen_ai.usage.cache_read.input_tokens").unwrap(),
            &json!({"intValue": "200"})
        );
        assert_eq!(
            attribute_of(span, "mtl.usage.provider.input_tokens").unwrap(),
            &json!({"intValue": "1200"})
        );
        assert!(attribute_of(span, "gen_ai.tool.name").is_none());
        assert!(span["startTimeUnixNano"].is_string());
        assert!(span["endTimeUnixNano"].is_string());
    }

    #[test]
    fn export_gate_negative_has_no_genai_attributes_in_telemetry_scope() {
        let run = synthetic_run(vec![inference_span()], "events_artifact");
        // No authority: provider identity is not witnessed => passive scope.
        let outcome = export_run(&run, &ExportOptions::default()).expect("exports");
        assert_eq!(outcome.posture, ExportPosture::MtlScope);
        assert_eq!(outcome.telemetry_spans, 1);
        assert_eq!(outcome.genai_spans, 0);

        let span = find_span(&outcome.payload, TELEMETRY_SCOPE);
        assert_eq!(span["name"], "mtl.request");
        let attributes = span["attributes"].as_array().unwrap();
        assert!(
            attributes
                .iter()
                .all(|attribute| !attribute["key"].as_str().unwrap().starts_with("gen_ai.")),
            "telemetry scope must never carry gen_ai.*"
        );
        assert_eq!(
            attribute_of(span, "mtl.request.model").unwrap(),
            &json!({"stringValue": "claude-opus-5-5"})
        );
        assert_eq!(
            attribute_of(span, "mtl.usage.provider.input_tokens").unwrap(),
            &json!({"intValue": "1200"})
        );
        assert_eq!(
            attribute_of(span, "mtl.finish_reasons").unwrap(),
            &json!({"arrayValue": {"values": [{"stringValue": "end_turn"}]}})
        );
        assert_eq!(
            attribute_of(span, "mtl.provider.basis").unwrap(),
            &json!({"stringValue": "none"})
        );
    }

    #[test]
    fn open_exchange_and_unknown_operation_fail_the_gate() {
        let mut open_span = inference_span();
        open_span.end_time_ns = None;
        open_span.open = true;
        open_span.duration_ms = None;
        let run = synthetic_run(vec![open_span], "events_artifact");
        let options = ExportOptions {
            authority: Some(authority()),
            ..ExportOptions::default()
        };
        let outcome = export_run(&run, &options).unwrap();
        assert_eq!(outcome.genai_spans, 0);
        assert_eq!(outcome.telemetry_spans, 1);

        let mut no_operation = inference_span();
        no_operation
            .attributes
            .retain(|attribute| attribute.key != "gen_ai.operation.name");
        let run = synthetic_run(vec![no_operation], "events_artifact");
        let outcome = export_run(&run, &options).unwrap();
        assert_eq!(outcome.genai_spans, 0);
        assert_eq!(outcome.telemetry_spans, 1);
    }

    #[test]
    fn invalid_ids_are_rejected_not_fabricated() {
        let mut span = inference_span();
        span.trace_id = "not-hex".to_string();
        let run = synthetic_run(vec![span], "events_artifact");
        let outcome = export_run(&run, &ExportOptions::default()).unwrap();
        assert_eq!(outcome.rejected_spans, 1);
        assert_eq!(outcome.total_spans(), 0);
        assert_eq!(
            outcome.http_response_body()["partialSuccess"]["rejectedSpans"],
            "1"
        );
    }

    #[test]
    fn invalid_provider_name_is_refused() {
        assert!(matches!(
            ExportAuthority::new("claude_code", ProviderBasis::Config),
            Err(ExportError::InvalidProviderName(_))
        ));
    }

    #[test]
    fn passive_run_is_synthetic_origin_and_resource_is_pinned() {
        let run = synthetic_run(vec![inference_span()], "events_artifact");
        let outcome = export_run(&run, &ExportOptions::default()).unwrap();
        let resource = &outcome.payload["resourceSpans"][0]["resource"]["attributes"];
        let value_of = |key: &str| {
            resource
                .as_array()
                .unwrap()
                .iter()
                .find(|attribute| attribute["key"].as_str() == Some(key))
                .map(|attribute| attribute["value"].clone())
        };
        assert_eq!(
            value_of("service.name"),
            Some(json!({"stringValue": "mtagentlens"}))
        );
        assert_eq!(
            value_of("mtl.run.id"),
            Some(json!({"stringValue": "run-1"}))
        );
        assert_eq!(
            value_of("mtl.capability"),
            Some(json!({"stringValue": "passive"}))
        );
        assert_eq!(
            value_of("mtl.schema.version"),
            Some(json!({"stringValue": attributes::schema_version()}))
        );
        assert_eq!(
            value_of("mtl.export.posture"),
            Some(json!({"stringValue": "mtl_scope"}))
        );
        assert_eq!(
            value_of("mtl.trace.origin"),
            Some(json!({"stringValue": "synthetic"}))
        );
        assert_eq!(
            value_of("mtl.source"),
            Some(json!({"stringValue": "artifact"}))
        );
    }

    #[test]
    fn batch_bounds_produce_partial_success() {
        let run = synthetic_run(vec![inference_span()], "events_artifact");
        let options = ExportOptions {
            max_spans: 0,
            ..ExportOptions::default()
        };
        let outcome = export_run(&run, &options).unwrap();
        assert_eq!(outcome.rejected_spans, 1);
        assert_eq!(outcome.total_spans(), 0);
        assert_eq!(outcome.posture, ExportPosture::LocalOnly);
        let body = outcome.http_response_body();
        assert_eq!(body["partialSuccess"]["rejectedSpans"], "1");
        assert!(
            body["partialSuccess"]["errorMessage"]
                .as_str()
                .unwrap()
                .contains("max_spans")
        );
    }

    #[test]
    fn export_import_round_trip_preserves_ids_sessions_and_source() {
        let run = synthetic_run(vec![inference_span()], "events_artifact");
        let options = ExportOptions {
            authority: Some(authority()),
            ..ExportOptions::default()
        };
        let outcome = export_run(&run, &options).unwrap();
        let imported = import_traces_value(&outcome.payload, &ImportOptions::default()).unwrap();
        assert_eq!(imported.run_id, "run-1");
        assert_eq!(imported.span_count, 1);
        assert_eq!(imported.diagnostics.source, "import");
        assert!(!imported.diagnostics.synthetic_ids);
        assert_eq!(imported.sessions.len(), 1);
        let session = &imported.sessions[0];
        assert_eq!(session.session_id, "s-100-1000");
        assert_eq!(session.derivation, "import");
        assert_eq!(session.profile, "S2");
        assert_eq!(session.requests, 1);
        assert_eq!(session.input_tokens, Some(1_400));
        assert_eq!(
            imported.scopes.iter().cloned().collect::<Vec<_>>(),
            vec![IMPORTED_SCOPE.to_string()]
        );
        let spans = &imported.spans["s-100-1000"];
        assert_eq!(spans.trace_id, "0123456789abcdef0123456789abcdef");
        assert_eq!(spans.spans[0].span_id, "0123456789abcdef");
        assert_eq!(spans.spans[0].trace_id, "0123456789abcdef0123456789abcdef");
        assert_eq!(spans.spans[0].name, "chat claude-opus-5-5");
        assert_eq!(spans.spans[0].kind, "CLIENT");
        assert_eq!(
            spans.spans[0]
                .attributes
                .iter()
                .find(|attribute| attribute.key == "mtl.import.scope")
                .and_then(|attribute| attribute.value.string_value.as_deref()),
            Some(IMPORTED_SCOPE)
        );
        let projected = imported.as_projected_run();
        assert_eq!(projected.run_id, "run-1");
        assert_eq!(projected.sessions.len(), 1);
    }

    #[test]
    fn non_otlp_and_oversized_payloads_are_rejected() {
        assert!(matches!(
            import_traces_value(&json!({"spans": []}), &ImportOptions::default()),
            Err(ImportError::NotOtlp(_))
        ));
        assert!(matches!(
            import_traces_value(&json!({"resourceSpans": []}), &ImportOptions::default()),
            Err(ImportError::NotOtlp(_))
        ));
        let options = ImportOptions {
            max_bytes: 8,
            ..ImportOptions::default()
        };
        assert!(matches!(
            import_traces_json(b"{\"resourceSpans\":[]}", &options),
            Err(ImportError::PayloadTooLarge { .. })
        ));
        let options = ImportOptions {
            max_spans: 1,
            ..ImportOptions::default()
        };
        let run = synthetic_run(vec![inference_span(), inference_span()], "events_artifact");
        let payload = export_run(&run, &ExportOptions::default()).unwrap().payload;
        assert!(matches!(
            import_traces_value(&payload, &options),
            Err(ImportError::TooManySpans { .. })
        ));
    }

    #[test]
    fn every_emitted_attribute_key_is_registered() {
        for authority in [None, Some(authority())] {
            let run = synthetic_run(
                vec![
                    inference_span(),
                    synthetic_span(
                        "s-100-1000",
                        "fedcba9876543210",
                        "0123456789abcdef0123456789abcdef",
                        "process",
                        "claude",
                        false,
                        vec![Attribute::int("process.pid", 4_001)],
                    ),
                ],
                "events_artifact",
            );
            let options = ExportOptions {
                authority,
                ..ExportOptions::default()
            };
            let outcome = export_run(&run, &options).unwrap();
            for resource in outcome.payload["resourceSpans"].as_array().unwrap() {
                for attribute in resource["resource"]["attributes"].as_array().unwrap() {
                    attributes::validate_emit_key(attribute["key"].as_str().unwrap())
                        .expect("resource attribute registered");
                }
                for scope in resource["scopeSpans"].as_array().unwrap() {
                    for span in scope["spans"].as_array().unwrap() {
                        for attribute in span["attributes"].as_array().unwrap() {
                            let key = attribute["key"].as_str().unwrap();
                            attributes::validate_emit_key(key)
                                .unwrap_or_else(|error| panic!("{error}"));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn exported_attributes_never_hit_the_forbidden_list() {
        let run = synthetic_run(vec![inference_span()], "events_artifact");
        for authority in [None, Some(authority())] {
            let options = ExportOptions {
                authority,
                ..ExportOptions::default()
            };
            let outcome = export_run(&run, &options).unwrap();
            let text = serde_json::to_string(&outcome.payload).unwrap();
            for forbidden in &attributes::registry().forbidden_emit {
                assert!(
                    !text.contains(&format!("\"{}\"", forbidden.key)),
                    "forbidden key {} leaked into export",
                    forbidden.key
                );
            }
        }
    }

    #[test]
    fn open_span_has_no_end_time_and_stays_open() {
        let mut span = inference_span();
        span.end_time_ns = None;
        span.open = true;
        span.duration_ms = None;
        let run = synthetic_run(vec![span], "events_artifact");
        let outcome = export_run(&run, &ExportOptions::default()).unwrap();
        let exported = find_span(&outcome.payload, TELEMETRY_SCOPE);
        assert!(exported.get("endTimeUnixNano").is_none());
        assert_eq!(exported["status"]["code"], 0);
    }
}
