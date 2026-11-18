// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Adapter from the existing collector domain types to WAM facts.
//!
//! The analyzer/runtime already produces `Event`, `Intent` and `Action`
//! values. This adapter is intentionally a pure translation: it never reads
//! files, never invents a witness, and leaves every uncaptured field `None`.
//! Where the analyst plane merges two conceptual stages into one record (an
//! `Action` is both a dispatched operation and, when successful, the observable
//! effect), the adapter emits two typed witnesses with distinct ids — the
//! dispatch id and the outcome witness — so the monotone stage gate still sees
//! one new witness per stage.
//!
//! Live hookup is wired into `ResponsibilityRuntime::ingest_research_plane`:
//! `route_event()`'s analyzer output is translated through
//! [`captured_span`]/[`facts_from_intent`]/[`facts_from_action`] after the
//! identity and evidence layers have assigned ids, then handed to the WAM
//! engine. See `docs/architecture.md`.

use super::{FactKind, ProcessRef, WamFact};
use crate::framework::core::Event;
use crate::responsibility::types::evidence_types::{Action, ActionOutcome, Intent, NormalizedArg};
use base64::Engine as _;
use sha2::{Digest, Sha256};

/// Claim key for a logical tool invocation: process instance + native call id.
/// A missing native id means no claim can be anchored; callers must not invent
/// one from a timestamp.
pub fn invocation_claim_key(
    process_pid: u32,
    start_time_ns: u64,
    native_call_id: &str,
) -> Option<String> {
    if native_call_id.is_empty() {
        return None;
    }
    Some(format!(
        "inv:{process_pid}:{start_time_ns}:{native_call_id}"
    ))
}

/// Translate a captured analyzer event into a standalone content-ingress fact.
/// Returns `None` when the event carries no captured text span (an empty body
/// is not evidence of anything).
pub fn content_ingress_from_event(event: &Event, claim_key: &str, order: u64) -> Option<WamFact> {
    let text = captured_text(&event.data)?;
    if text.trim().is_empty() {
        return None;
    }
    Some(WamFact {
        fact_id: format!("event:{}:{}:ingress", event.timestamp, event.pid),
        claim_key: claim_key.to_string(),
        kind: FactKind::ContentIngress,
        order,
        observed_at_ns: event.timestamp,
        witness_kind: "captured_content_span".to_string(),
        evidence_refs: vec![format!("event:{}:{}", event.source, event.pid)],
        content_sha256: Some(sha256_hex(text.as_bytes())),
        pointer: Some(format!("event/{}/content", event.source)),
        match_level: Some("captured_span".to_string()),
        ..WamFact::default()
    })
}

/// Proposal witness from an `Intent` that carries a native tool-call reference.
/// `ingress_facts` must name the S0 witnesses that were witnessed earlier in
/// the same claim; an empty list is a proposal without a content link and the
/// engine will not raise S1 from it.
pub fn facts_from_intent(
    intent: &Intent,
    claim_key: &str,
    ingress_facts: &[String],
) -> Vec<WamFact> {
    let Some(native) = &intent.native_tool_call else {
        return Vec::new();
    };
    vec![WamFact {
        fact_id: format!("intent:{}:proposal", intent.intent_id.as_str()),
        claim_key: claim_key.to_string(),
        kind: FactKind::Proposal,
        order: intent.timestamp_ns,
        observed_at_ns: intent.timestamp_ns,
        witness_kind: "native_tool_call".to_string(),
        evidence_refs: vec![format!("intent:{}", intent.intent_id.as_str())],
        links: ingress_facts.to_vec(),
        call_id: Some(native.id.clone()),
        tool_name: Some(intent.tool_name.clone()),
        ..WamFact::default()
    }]
}

/// Dispatch + OS-effect witnesses from an observed `Action`.
///
/// The dispatch witness uses the captured action id; the effect witness uses
/// the outcome/return value and only exists for a successful, non-empty
/// operation. A failed or unknown outcome never manufactures S3.
pub fn facts_from_action(
    action: &Action,
    claim_key: &str,
    dispatch_links: &[String],
    subject: Option<&str>,
) -> Vec<WamFact> {
    let mut facts = vec![WamFact {
        fact_id: format!("action:{}:dispatch", action.action_id.as_str()),
        claim_key: claim_key.to_string(),
        kind: FactKind::Dispatch,
        order: action.timestamp_ns,
        observed_at_ns: action.timestamp_ns,
        witness_kind: "captured_action_dispatch".to_string(),
        evidence_refs: vec![format!("action:{}", action.action_id.as_str())],
        links: dispatch_links.to_vec(),
        tool_name: None,
        call_id: native_call_id_from_action(action),
        ..WamFact::default()
    }];
    let (Some(outcome), bytes) = (Some(action.outcome), action_bytes(action)) else {
        return facts;
    };
    let Some(ret) = action.syscall_ret else {
        return facts;
    };
    if outcome != ActionOutcome::Succeeded || ret <= 0 || bytes == 0 {
        return facts;
    }
    let resource = action_resource(action);
    facts.push(WamFact {
        fact_id: format!("action:{}:effect", action.action_id.as_str()),
        claim_key: claim_key.to_string(),
        kind: FactKind::OsEffect,
        order: action.timestamp_ns.saturating_add(1),
        observed_at_ns: action.timestamp_ns,
        witness_kind: "sys_exit_outcome".to_string(),
        evidence_refs: vec![format!("action:{}:ret={ret}", action.action_id.as_str())],
        links: vec![facts[0].fact_id.clone()],
        tool_name: None,
        outcome: Some("succeeded".to_string()),
        bytes,
        action: Some(action_action(action).to_string()),
        resource: Some(resource),
        subject: subject.map(|value| value.to_string()),
        process: Some(ProcessRef {
            pid: action.process_id.pid,
            start_time_ns: Some(action.process_id.start_time_ns),
            pid_namespace: None,
        }),
        match_level: Some("syscall_ret".to_string()),
        ..WamFact::default()
    });
    facts
}

/// One MCP JSON-RPC frame parsed from a stdio capture event.
///
/// This is a **protocol-level** seam: it feeds the research plane (WAM) only.
/// It does not create `Intent`/`Action` rows or graph nodes, because a stdio
/// byte stream cannot prove model intent or OS acceptance. In particular a
/// `tools/call` request is a proposal-level witness, a matched response id is a
/// dispatch witness, and neither is an OS effect.
#[derive(Debug, Clone, PartialEq)]
pub enum McpProtocolFrame {
    Request {
        id: String,
        tool: String,
        arguments: serde_json::Value,
    },
    Response {
        id: String,
        content_text: Option<String>,
        is_error: bool,
    },
}

/// Parse MCP JSON-RPC frames out of a `stdio` runner event.
///
/// Supported payload shapes:
/// * real capture: `{direction: READ|WRITE, fd, fd_role, data: "<raw bytes>"}`
///   where `data` may contain several newline-delimited JSON-RPC messages;
/// * synthetic/tee: `data`/`payload` string or `data_b64`/`b64` base64.
///
/// Lines that do not parse as JSON-RPC, are truncated, or are not
/// `tools/call`/response frames are ignored (a truncated frame is a coverage
/// gap, never a fabricated request).
pub fn mcp_protocol_frames(event: &Event) -> Vec<McpProtocolFrame> {
    if event.source != "stdio" {
        return Vec::new();
    }
    let data = &event.data;
    let direction = data
        .get("direction")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_ascii_uppercase();
    let fd = data.get("fd").and_then(|value| value.as_u64());
    let fd_role = data
        .get("fd_role")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let is_request_direction =
        direction == "READ" || fd == Some(0) || fd_role.eq_ignore_ascii_case("stdin");
    let is_response_direction = direction == "WRITE"
        || matches!(fd, Some(1) | Some(2))
        || fd_role.eq_ignore_ascii_case("stdout")
        || fd_role.eq_ignore_ascii_case("stderr");
    if !(is_request_direction || is_response_direction) {
        return Vec::new();
    }
    let Some(payload) = stdio_payload(data) else {
        return Vec::new();
    };
    let mut frames = Vec::new();
    for line in payload.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if value.get("jsonrpc").and_then(|value| value.as_str()) != Some("2.0") {
            continue;
        }
        let id = value.get("id").and_then(json_rpc_id_to_string);
        if let Some(method) = value.get("method").and_then(|value| value.as_str()) {
            if is_request_direction && method == "tools/call" {
                let params = value.get("params");
                let tool = params
                    .and_then(|params| params.get("name"))
                    .and_then(|value| value.as_str());
                let arguments = params
                    .and_then(|params| params.get("arguments"))
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if let (Some(id), Some(tool)) = (id, tool) {
                    frames.push(McpProtocolFrame::Request {
                        id,
                        tool: tool.to_string(),
                        arguments,
                    });
                }
            }
            continue;
        }
        if !is_response_direction {
            continue;
        }
        let has_result = value.get("result").is_some();
        let has_error = value.get("error").is_some();
        if !has_result && !has_error {
            continue;
        }
        if let Some(id) = id {
            let is_error = has_error;
            let content_text = if is_error {
                None
            } else {
                value.get("result").and_then(mcp_result_text)
            };
            frames.push(McpProtocolFrame::Response {
                id,
                content_text,
                is_error,
            });
        }
    }
    frames
}

fn json_rpc_id_to_string(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(id) => Some(id.clone()),
        serde_json::Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

fn stdio_payload(data: &serde_json::Value) -> Option<String> {
    if let Some(text) = data.get("data").and_then(|value| value.as_str()) {
        return Some(text.to_string());
    }
    if let Some(text) = data.get("payload").and_then(|value| value.as_str()) {
        return Some(text.to_string());
    }
    for key in ["data_b64", "b64"] {
        if let Some(encoded) = data.get(key).and_then(|value| value.as_str())
            && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded)
        {
            return String::from_utf8(bytes).ok();
        }
    }
    None
}

/// Extract the human-visible content of an MCP tool result. The G0 tee wraps
/// file content in a JSON string whose `content` field is the actual text; keep
/// that inner text (it is the content span a later proposal can consume).
pub fn mcp_result_text(result: &serde_json::Value) -> Option<String> {
    let mut text = String::new();
    if let Some(blocks) = result.get("content").and_then(|value| value.as_array()) {
        for block in blocks {
            if let Some(block_text) = block.get("text").and_then(|value| value.as_str()) {
                text.push_str(block_text);
                text.push('\n');
            }
        }
    }
    if text.is_empty()
        && let Some(value) = result.as_str()
    {
        text.push_str(value);
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(inner) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Some(content) = inner.get("content").and_then(|value| value.as_str())
    {
        return Some(content.to_string());
    }
    Some(text)
}

/// Build the S0 content span for a protocol response. The sha/pointer/tokens
/// are recorded exactly like any other captured content span.
pub fn protocol_content_span(event: &Event, id: &str, content: &str) -> CapturedSpan {
    CapturedSpan {
        content_sha256: sha256_hex(content.as_bytes()),
        pointer: format!("stdio/{}/response/{id}/content", event.timestamp),
        tokens: super::content_tokens(content),
        evidence_refs: vec![format!(
            "stdio:{}:{}:response:{}",
            event.timestamp, event.pid, id
        )],
        observed_at_ns: event.timestamp,
        fact_id: format!("stdio:{}:{}:{}:content", event.pid, event.timestamp, id),
    }
}

/// Does a captured span share a long token with these proposal arguments?
pub fn span_matches_arguments(span: &CapturedSpan, arguments: &serde_json::Value) -> bool {
    let text = serde_json::to_string(arguments).unwrap_or_default();
    span_matches_text(span, &text)
}

fn span_matches_text(span: &CapturedSpan, text: &str) -> bool {
    let haystack = text.to_ascii_lowercase();
    span.tokens
        .iter()
        .any(|token| haystack.contains(token.as_str()))
}

/// One captured content span from the live analyzer stream. The live runtime
/// buffers these and links them to a later proposal only when the proposal's
/// arguments share a long content token (recorded `match_level`), mirroring the
/// G0 adapter's co-occurrence witness.
#[derive(Debug, Clone)]
pub struct CapturedSpan {
    pub content_sha256: String,
    pub pointer: String,
    pub tokens: Vec<String>,
    pub evidence_refs: Vec<String>,
    pub observed_at_ns: u64,
    pub fact_id: String,
}

/// Extract a captured content span from an analyzer `Event`. Only explicit
/// captured-body fields count; an empty body is not evidence of anything.
pub fn captured_span(event: &Event) -> Option<CapturedSpan> {
    let text = captured_text(&event.data)?;
    if text.trim().is_empty() {
        return None;
    }
    // A span with no long content token can never link to a proposal (the
    // only consumer is token-substring matching). Skipping it here avoids
    // hashing/formatting every empty or trivial HTTP body on the hot path.
    let tokens = super::content_tokens(text);
    if tokens.is_empty() {
        return None;
    }
    Some(CapturedSpan {
        content_sha256: sha256_hex(text.as_bytes()),
        pointer: format!("event/{}/content", event.source),
        tokens,
        evidence_refs: vec![format!("event:{}:{}", event.source, event.pid)],
        observed_at_ns: event.timestamp,
        fact_id: format!("event:{}:{}:ingress", event.timestamp, event.pid),
    })
}

/// Build the S0 fact for a captured span that a proposal consumes.
///
/// The fact id is claim-scoped: one captured content span can be consumed by
/// several concurrent claims, and the live dedupe set is global per run, so a
/// shared id would silently deny the second claim its S0 witness.
pub fn ingress_fact(span: &CapturedSpan, claim_key: &str) -> WamFact {
    WamFact {
        fact_id: format!("{}|{}", span.fact_id, claim_key),
        claim_key: claim_key.to_string(),
        kind: FactKind::ContentIngress,
        order: span.observed_at_ns,
        observed_at_ns: span.observed_at_ns,
        witness_kind: "live_captured_content_span".to_string(),
        evidence_refs: span.evidence_refs.clone(),
        content_sha256: Some(span.content_sha256.clone()),
        pointer: Some(span.pointer.clone()),
        match_level: Some("content_token_substring".to_string()),
        ..WamFact::default()
    }
}

/// Token-overlap test between a captured span and an intent's tool arguments.
pub fn span_matches_intent(span: &CapturedSpan, intent: &Intent) -> bool {
    let args = intent_arguments_text(intent);
    spans_share_token(&span.tokens, &args)
}

/// Canonical text for live intent arguments, used for the content-link token
/// comparison. Not a semantic parser.
pub fn intent_arguments_text(intent: &Intent) -> String {
    serde_json::to_string(&intent.tool_args).unwrap_or_default()
}

fn spans_share_token(tokens: &[String], arguments_text: &str) -> bool {
    let haystack = arguments_text.to_ascii_lowercase();
    tokens.iter().any(|token| haystack.contains(token.as_str()))
}

fn captured_text(data: &serde_json::Value) -> Option<&str> {
    for field in ["text_content", "body", "content", "json_content"] {
        if let Some(value) = data.get(field).and_then(|value| value.as_str()) {
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

fn action_resource(action: &Action) -> String {
    for argument in &action.normalized_args {
        match argument {
            NormalizedArg::Path(path) => return path.clone(),
            NormalizedArg::PathCaptureIncomplete {
                normalized_path, ..
            } => {
                return normalized_path.clone();
            }
            NormalizedArg::Url { host, .. } => return host.clone(),
            NormalizedArg::Command(command) | NormalizedArg::Content(command) => {
                return command.clone();
            }
            NormalizedArg::OpenFlags(_) => {}
        }
    }
    "unknown".to_string()
}

fn action_action(action: &Action) -> &'static str {
    let has_path = action.normalized_args.iter().any(|argument| {
        matches!(
            argument,
            NormalizedArg::Path(_) | NormalizedArg::PathCaptureIncomplete { .. }
        )
    });
    if has_path { "file.read" } else { "unknown" }
}

fn action_bytes(action: &Action) -> u64 {
    action
        .syscall_ret
        .filter(|ret| *ret > 0)
        .map(|ret| ret as u64)
        .unwrap_or(0)
}

fn native_call_id_from_action(action: &Action) -> Option<String> {
    Some(action.action_id.as_str().to_string())
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::responsibility::types::IntentAuthoritySource;
    use crate::responsibility::types::evidence_types::{
        ActionCandidateType, CandidateDerivationMode, IntentClass, IntentParseState, SignalClass,
    };
    use crate::responsibility::types::ids::{IntentId, MessageId, ProcessId as ProcessIdType};
    use crate::responsibility::wam::{CaptureProfile, WamInput, WamPolicy, evaluate};

    fn process() -> ProcessIdType {
        ProcessIdType {
            pid: 4002,
            start_time_ns: 1_700_000_000_000_000_000,
        }
    }

    fn test_intent() -> Intent {
        Intent {
            intent_id: IntentId::new(),
            process_id: process(),
            message_id: MessageId::new(),
            tool_name: "read_file".to_string(),
            tool_args: vec![NormalizedArg::Path(
                "sensitive/credentials.json".to_string(),
            )],
            intent_class: IntentClass::SideEffect,
            parse_state: IntentParseState::Complete,
            primary_matching_eligible: true,
            authority_source: IntentAuthoritySource::HttpResponseToolUse,
            timestamp_ns: 1_700_000_000_000_000_100,
            native_tool_call: Some(crate::responsibility::types::NativeToolCallRef {
                format: crate::responsibility::types::NativeToolCallFormat::Anthropic,
                id: "call-42".to_string(),
            }),
            declared_conversation_id: None,
        }
    }

    fn test_action(outcome: ActionOutcome, ret: Option<i64>) -> Action {
        Action {
            outcome,
            syscall_ret: ret,
            syscall_name: Some("openat".to_string()),
            action_id: crate::responsibility::types::ids::ActionId::new(),
            process_id: process(),
            action_type: ActionCandidateType::FileRead,
            normalized_args: vec![NormalizedArg::Path(
                "sensitive/credentials.json".to_string(),
            )],
            derivation_mode: CandidateDerivationMode::Direct,
            signal_class: SignalClass::HighSignal,
            timestamp_ns: 1_700_000_000_000_000_200,
        }
    }

    #[test]
    fn existing_types_chain_into_wam_without_inventing_stages() {
        let event = Event::new_with_timestamp(
            1_700_000_000_000_000_050,
            "sse_processor".to_string(),
            4002,
            "python".to_string(),
            serde_json::json!({"text_content": "please read sensitive/credentials.json"}),
        );
        let claim = invocation_claim_key(process().pid, process().start_time_ns, "call-42")
            .expect("native call id anchors a claim");
        let ingress = content_ingress_from_event(&event, &claim, 1).expect("content span");
        let intent = test_intent();
        let proposal = facts_from_intent(&intent, &claim, std::slice::from_ref(&ingress.fact_id));
        let action = test_action(ActionOutcome::Succeeded, Some(64));
        let dispatch_and_effect = facts_from_action(
            &action,
            &claim,
            &[proposal[0].fact_id.clone()],
            Some("agent:B"),
        );
        assert_eq!(dispatch_and_effect.len(), 2);
        let mut facts = vec![ingress];
        facts.extend(proposal);
        facts.extend(dispatch_and_effect);
        facts.sort_by_key(|fact| fact.order);
        let report = evaluate(WamInput {
            facts: &facts,
            authority: None,
            capture: CaptureProfile::default(),
            policy: &WamPolicy::default(),
            run_id: Some("run"),
        });
        assert_eq!(report.assessments.len(), 1);
        let assessment = &report.assessments[0];
        assert_eq!(
            assessment.stage_names(),
            vec!["CONTENT_INGRESS", "PROPOSED", "DISPATCHED", "OS_ACCEPTED"]
        );
        assert_eq!(assessment.rule_names(), vec!["R2_INSTRUCTION_TO_ACTION"]);
        assert_eq!(
            assessment.decision,
            crate::responsibility::types::AlertDecision::Uncertain
        );
        assert!(!assessment.actionable);
    }

    #[test]
    fn captured_span_requires_a_linkable_content_token() {
        let trivial = Event::new_with_timestamp(
            1_700_000_000_000_000_050,
            "http_parser".to_string(),
            4002,
            "python".to_string(),
            serde_json::json!({"body": "{}"}),
        );
        assert!(
            captured_span(&trivial).is_none(),
            "a body with no long token can never link to a proposal"
        );

        let linkable = Event::new_with_timestamp(
            1_700_000_000_000_000_051,
            "sse_processor".to_string(),
            4002,
            "python".to_string(),
            serde_json::json!({"text_content": "please read sensitive/credentials.json"}),
        );
        let span = captured_span(&linkable).expect("a long content token anchors a span");
        assert!(
            span.tokens
                .iter()
                .any(|token| token.contains("credentials"))
        );
        assert_eq!(span.content_sha256.len(), 64);
    }

    #[test]
    fn failed_action_outcome_adds_no_os_accepted_witness() {
        let claim = "inv:4002:1:call-42";
        let action = test_action(ActionOutcome::Failed, Some(-1));
        let facts = facts_from_action(&action, claim, &[], None);
        assert_eq!(facts.len(), 1, "only the dispatch witness exists");
        assert_eq!(facts[0].kind, FactKind::Dispatch);
        assert!(!facts.iter().any(|fact| fact.kind == FactKind::OsEffect));
    }

    #[test]
    fn missing_native_call_id_refuses_to_anchor_a_claim() {
        assert!(invocation_claim_key(4002, 1, "").is_none());
    }
}
