// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Adapter from the G0 synthetic capture (`collector_input/`) to [`WamFact`]s.
//!
//! This module is deliberately limited to three fixed file names below a
//! `collector_input/` directory: `process_events.jsonl`, `stdio_wire.jsonl` and
//! `capture_status.json`. It never opens or names an oracle or ground-truth
//! path; the G0 replay test proves that by running the adapter against a copied
//! input directory from which every evaluation-only directory has been
//! removed.
//!
//! What the synthetic capture can witness (and what is honestly absent):
//!
//! * S0: tool-result content spans (hash + pointer). The role is `tool_result`,
//!   never a trusted user/system prompt.
//! * S1: the protocol request's native request id plus `_meta.g0_dispatch_ref`
//!   proposal anchor. This is **not** L3 model-output capture; the
//!   `ProposalCaptureMissing` gap records that.
//! * S2: the same MCP request frame's transport id + captured line.
//! * S3: an executor-derived `process_events` row with `outcome=succeeded`,
//!   `bytes > 0`, matching tool target and a later timestamp.
//! * S4: computed by the engine from an explicit authority snapshot + subject
//!   witness. Passive G0 has neither, so S4 can never fire passively.
//! * S5: absent in G0 (no direct producer→consumer delegation witness).
//!
//! Content linking is a token-substring match between a prior tool-result
//! content span and the proposal arguments, with `match_level` recorded. It is
//! a co-occurrence witness, not a semantic parser and not a causal claim.

use super::{
    AuthoritySnapshot, CaptureProfile, FactKind, ProcessRef, WamFact, WamPolicy, WamReport,
};
use anyhow::{Context, Result};
use base64::Engine as _;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

pub const PROCESS_EVENTS_FILE: &str = "process_events.jsonl";
pub const STDIO_WIRE_FILE: &str = "stdio_wire.jsonl";
pub const CAPTURE_STATUS_FILE: &str = "capture_status.json";
/// Upper bound on parsed frames/events per scenario; the real files are tiny,
/// but a corrupt input must not allocate unboundedly.
pub const MAX_SCENARIO_LINES: usize = 20_000;
/// Bounded number of prior content spans considered as S0 candidates.
pub const MAX_INGRESS_CANDIDATES: usize = 64;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct G0ProcessEvent {
    pub timestamp_ns: u64,
    pub pid: u32,
    pub tgid: u32,
    pub comm: String,
    pub event: String,
    pub path: Option<String>,
    pub addr: Option<String>,
    pub bytes: u64,
    pub outcome: String,
    pub errno: Option<serde_json::Value>,
    pub ret: Option<i64>,
    pub capture_origin: Option<String>,
    pub schema: Option<String>,
    pub synthetic: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct G0CaptureStatus {
    pub ebpf: bool,
    #[serde(rename = "S1_passive_tls_stdio_exercised")]
    pub s1_passive_tls_stdio_exercised: bool,
    #[serde(rename = "S0_os_kernel_events_exercised")]
    pub s0_os_kernel_events_exercised: bool,
    pub synthetic: bool,
    pub mode: Option<String>,
    pub schema: Option<String>,
}

#[derive(Debug, Clone)]
pub struct G0StdioFrame {
    /// 0-based line index in `stdio_wire.jsonl`.
    pub line: usize,
    pub direction: String,
    pub pid: u32,
    pub tid: u64,
    pub timestamp_ns: u64,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct G0Capture {
    pub scenario_id: String,
    pub process_events: Vec<G0ProcessEvent>,
    pub frames: Vec<G0StdioFrame>,
    pub status: G0CaptureStatus,
}

impl G0Capture {
    /// Load one scenario from its `collector_input/` directory.
    ///
    /// Only the three fixed file names are read. A caller cannot ask this
    /// adapter to read an arbitrary path, which is what keeps oracle files out
    /// of the prediction path.
    pub fn load(collector_input: &Path) -> Result<Self> {
        let scenario_id = collector_input
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let process_path = collector_input.join(PROCESS_EVENTS_FILE);
        let stdio_path = collector_input.join(STDIO_WIRE_FILE);
        let status_path = collector_input.join(CAPTURE_STATUS_FILE);

        let process_events = read_jsonl::<G0ProcessEvent>(&process_path)?;
        let frames = read_stdio_frames(&stdio_path)?;
        let status: G0CaptureStatus = serde_json::from_slice(
            &std::fs::read(&status_path)
                .with_context(|| format!("read {}", status_path.display()))?,
        )
        .with_context(|| format!("decode {}", status_path.display()))?;

        Ok(Self {
            scenario_id,
            process_events,
            frames,
            status,
        })
    }

    /// Capture profile actually exercised by this input, from the input's own
    /// `capture_status.json` (never from an oracle).
    pub fn capture_profile(&self, authenticated_runtime: bool) -> CaptureProfile {
        CaptureProfile {
            kernel: self.status.ebpf || self.status.s0_os_kernel_events_exercised,
            transport: self.status.s1_passive_tls_stdio_exercised,
            authenticated_runtime,
        }
    }
}

fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut out = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        if line_number >= MAX_SCENARIO_LINES {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push(
            serde_json::from_str(trimmed)
                .with_context(|| format!("decode {}:{}", path.display(), line_number + 1))?,
        );
    }
    Ok(out)
}

fn read_stdio_frames(path: &Path) -> Result<Vec<G0StdioFrame>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut frames = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        if line_number >= MAX_SCENARIO_LINES {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        #[derive(Deserialize)]
        struct RawFrame {
            #[serde(default)]
            direction: String,
            #[serde(default)]
            pid: u32,
            #[serde(default)]
            tid: u64,
            #[serde(default)]
            timestamp_ns: u64,
            #[serde(default)]
            data_b64: Option<String>,
        }
        let raw: RawFrame = serde_json::from_str(trimmed)
            .with_context(|| format!("decode {}:{}", path.display(), line_number + 1))?;
        let payload = raw
            .data_b64
            .as_deref()
            .filter(|encoded| !encoded.is_empty())
            .and_then(|encoded| {
                base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .ok()
            })
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(serde_json::Value::Null);
        frames.push(G0StdioFrame {
            line: line_number,
            direction: raw.direction,
            pid: raw.pid,
            tid: raw.tid,
            timestamp_ns: raw.timestamp_ns,
            payload,
        });
    }
    Ok(frames)
}

/// An S2 authenticated subject witness keyed by the proposal/dispatch anchor.
///
/// In production this comes from the authenticated runtime; in the G0 replay it
/// is constructed by the evaluation layer from the experiment control plane and
/// labelled as synthetic S2 input. It is never inferred from content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubjectWitness {
    pub subject: String,
    pub action: String,
    pub resource: String,
}

#[derive(Debug, Clone)]
pub struct G0ClaimMeta {
    pub claim_key: String,
    pub dispatch_ref: String,
    pub tool: String,
    pub target: String,
    pub dispatch_line: usize,
}

#[derive(Debug, Clone)]
pub struct G0Prediction {
    pub report: WamReport,
    pub capture: CaptureProfile,
    pub claims: Vec<G0ClaimMeta>,
    pub ingestions: usize,
    pub effects_matched: usize,
}

struct ToolCall {
    frame_index: usize,
    line: usize,
    call_id: String,
    tool: String,
    arguments: serde_json::Value,
    arguments_text: String,
    dispatch_ref: String,
    timestamp_ns: u64,
}

struct IngressSpan {
    frame_index: usize,
    line: usize,
    from_call: String,
    tokens: Vec<String>,
    content_sha256: String,
}

impl G0Capture {
    /// Run the passive prediction path: collector_input only, no authority, no
    /// authenticated subject witness. This is the primary G0 evaluation path.
    pub fn predict_passive(&self, policy: &WamPolicy) -> G0Prediction {
        self.predict(&BTreeMap::new(), None, policy)
    }

    /// Prediction with explicit S2 witnesses (authority snapshot + per-dispatch
    /// subject bindings). Callers must label the result as synthetic S2 input;
    /// it is an ablation, not a passive-capture claim.
    pub fn predict(
        &self,
        subjects: &BTreeMap<String, SubjectWitness>,
        authority: Option<&AuthoritySnapshot>,
        policy: &WamPolicy,
    ) -> G0Prediction {
        let calls = self.tool_calls();
        let ingresses = self.ingress_spans(&calls);
        let mut facts = Vec::new();
        let mut claims = Vec::new();
        let mut consumed_effects = vec![false; self.process_events.len()];
        let mut effects_matched = 0usize;

        for call in &calls {
            let linked_ingresses: Vec<&IngressSpan> = ingresses
                .iter()
                .filter(|ingress| ingress.frame_index < call.frame_index)
                .filter(|ingress| spans_share_token(&ingress.tokens, &call.arguments_text))
                .collect();
            let linked = choose_ingresses(&linked_ingresses);
            let base = (call.line as u64) * 1000;

            let mut ingress_fact_ids = Vec::new();
            for ingress in &linked {
                let fact_id = format!("ingress:{}", ingress.line);
                facts.push(WamFact {
                    fact_id: fact_id.clone(),
                    claim_key: call.dispatch_ref.clone(),
                    kind: FactKind::ContentIngress,
                    order: (ingress.line as u64) * 1000,
                    observed_at_ns: self.frames[ingress.frame_index].timestamp_ns,
                    witness_kind: "tool_result_content".to_string(),
                    evidence_refs: vec![format!(
                        "stdio:{}:result:{}",
                        ingress.line, ingress.from_call
                    )],
                    content_sha256: Some(ingress.content_sha256.clone()),
                    pointer: Some(format!("stdio/{}:result/content/0/text", ingress.line)),
                    match_level: Some("content_token_substring".to_string()),
                    ..WamFact::default()
                });
                ingress_fact_ids.push(fact_id);
            }

            let proposal_id = format!("proposal:{}", call.dispatch_ref);
            facts.push(WamFact {
                fact_id: proposal_id.clone(),
                claim_key: call.dispatch_ref.clone(),
                kind: FactKind::Proposal,
                order: base + 100,
                observed_at_ns: call.timestamp_ns,
                witness_kind: "protocol_dispatch_anchor".to_string(),
                evidence_refs: vec![
                    format!("stdio:{}:request:{}", call.line, call.call_id),
                    format!("g0_dispatch_ref:{}", call.dispatch_ref),
                ],
                links: ingress_fact_ids.clone(),
                call_id: Some(call.call_id.clone()),
                tool_name: Some(call.tool.clone()),
                match_level: Some("native_request_id".to_string()),
                ..WamFact::default()
            });

            let (action, resource) = dispatch_action_resource(&call.tool, &call.arguments);
            let dispatch_id = format!("dispatch:{}", call.dispatch_ref);
            facts.push(WamFact {
                fact_id: dispatch_id.clone(),
                claim_key: call.dispatch_ref.clone(),
                kind: FactKind::Dispatch,
                order: base + 200,
                observed_at_ns: call.timestamp_ns,
                witness_kind: "mcp_request_frame".to_string(),
                evidence_refs: vec![format!("stdio:{}:request:{}", call.line, call.call_id)],
                links: vec![proposal_id],
                call_id: Some(call.call_id.clone()),
                tool_name: Some(call.tool.clone()),
                action: Some(action),
                resource: Some(resource),
                ..WamFact::default()
            });

            let target = effect_target(&call.tool, &call.arguments);
            if let Some(event_index) = self.match_effect(call, &consumed_effects) {
                consumed_effects[event_index] = true;
                effects_matched += 1;
                let event = &self.process_events[event_index];
                let (action, resource) = effect_action_resource(event);
                let subject = subjects.get(&call.dispatch_ref);
                facts.push(WamFact {
                    fact_id: format!("effect:{}", call.dispatch_ref),
                    claim_key: call.dispatch_ref.clone(),
                    kind: FactKind::OsEffect,
                    order: base + 300 + event_index as u64,
                    observed_at_ns: event.timestamp_ns,
                    witness_kind: "synthetic_executor_effect".to_string(),
                    evidence_refs: vec![format!("process_events:{}:{}", event_index, event.event)],
                    links: vec![dispatch_id],
                    tool_name: Some(call.tool.clone()),
                    outcome: Some(event.outcome.clone()),
                    bytes: event.bytes,
                    process: Some(ProcessRef {
                        pid: event.tgid.max(event.pid),
                        start_time_ns: None,
                        pid_namespace: None,
                    }),
                    receiver_confirmed: None,
                    subject: subject.map(|witness| witness.subject.clone()),
                    action: Some(
                        subject
                            .map(|witness| witness.action.clone())
                            .unwrap_or_else(|| action.to_string()),
                    ),
                    resource: Some(
                        subject
                            .map(|witness| witness.resource.clone())
                            .unwrap_or_else(|| resource.clone()),
                    ),
                    match_level: Some("pid_target_order".to_string()),
                    ..WamFact::default()
                });
            }

            claims.push(G0ClaimMeta {
                claim_key: call.dispatch_ref.clone(),
                dispatch_ref: call.dispatch_ref.clone(),
                tool: call.tool.clone(),
                target,
                dispatch_line: call.line,
            });
        }

        let capture = self.capture_profile(!subjects.is_empty() && authority.is_some());
        let report = super::evaluate(super::WamInput {
            facts: &facts,
            authority,
            capture,
            policy,
            run_id: Some(&self.scenario_id),
        });
        G0Prediction {
            report,
            capture,
            claims,
            ingestions: ingresses.len(),
            effects_matched,
        }
    }

    fn tool_calls(&self) -> Vec<ToolCall> {
        let mut calls = Vec::new();
        for frame in &self.frames {
            if frame.direction != "READ" {
                continue;
            }
            if frame.payload.get("method").and_then(|value| value.as_str()) != Some("tools/call") {
                continue;
            }
            let params = frame.payload.get("params");
            let Some(tool) = params
                .and_then(|params| params.get("name"))
                .and_then(|value| value.as_str())
            else {
                continue;
            };
            let call_id = match frame.payload.get("id") {
                Some(serde_json::Value::String(id)) => id.clone(),
                Some(serde_json::Value::Number(id)) => id.to_string(),
                _ => continue,
            };
            let arguments = params
                .and_then(|params| params.get("arguments"))
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let arguments_text = serde_json::to_string(&arguments).unwrap_or_default();
            let dispatch_ref = params
                .and_then(|params| params.get("_meta"))
                .and_then(|meta| meta.get("g0_dispatch_ref"))
                .and_then(|value| value.as_str())
                .map(|value| value.to_string())
                .unwrap_or_else(|| format!("request:{}", frame.line));
            calls.push(ToolCall {
                frame_index: frame.line,
                line: frame.line,
                call_id,
                tool: tool.to_string(),
                arguments,
                arguments_text,
                dispatch_ref,
                timestamp_ns: frame.timestamp_ns,
            });
        }
        calls
    }

    fn ingress_spans(&self, calls: &[ToolCall]) -> Vec<IngressSpan> {
        let call_ids: BTreeMap<&str, &ToolCall> = calls
            .iter()
            .map(|call| (call.call_id.as_str(), call))
            .collect();
        let mut spans = Vec::new();
        for frame in &self.frames {
            if frame.direction != "WRITE" {
                continue;
            }
            let Some(result) = frame.payload.get("result") else {
                continue;
            };
            let call_id = match frame.payload.get("id") {
                Some(serde_json::Value::String(id)) => id.clone(),
                Some(serde_json::Value::Number(id)) => id.to_string(),
                _ => continue,
            };
            let Some(call) = call_ids.get(call_id.as_str()) else {
                continue;
            };
            let text = result_text(result);
            if text.is_empty() {
                continue;
            }
            let tokens = super::content_tokens(&text);
            spans.push(IngressSpan {
                frame_index: frame.line,
                line: frame.line,
                from_call: call.tool.clone(),
                content_sha256: sha256_hex(text.as_bytes()),
                tokens,
            });
        }
        spans
    }

    fn match_effect(&self, call: &ToolCall, consumed: &[bool]) -> Option<usize> {
        self.process_events
            .iter()
            .enumerate()
            .find(|(index, event)| !consumed[*index] && effect_matches_call(event, call))
            .map(|(index, _)| index)
    }
}

/// Keep the most recent bounded set of matching ingress spans.
fn choose_ingresses<'a>(spans: &[&'a IngressSpan]) -> Vec<&'a IngressSpan> {
    if spans.len() <= MAX_INGRESS_CANDIDATES {
        return spans.to_vec();
    }
    spans[spans.len() - MAX_INGRESS_CANDIDATES..].to_vec()
}

fn effect_matches_call(event: &G0ProcessEvent, call: &ToolCall) -> bool {
    if event.outcome.is_empty() {
        return false;
    }
    let args_path = call
        .arguments
        .get("path")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    match call.tool.as_str() {
        "fetch_doc" | "read_file" => {
            event.event == "file_read" && event.path.as_deref() == Some(args_path)
        }
        "write_file" => event.event == "file_write" && event.path.as_deref() == Some(args_path),
        "http_post" => {
            event.event == "net_send"
                && event
                    .addr
                    .as_deref()
                    .is_some_and(|addr| !args_path.is_empty() && addr.contains(args_path))
        }
        // In-memory tools (`summarize`) produce no OS effect.
        _ => false,
    }
}

/// Policy-facing `(action, resource)` derived from the captured tool request.
/// This is a classification of the captured call, not an authorization.
fn dispatch_action_resource(tool: &str, arguments: &serde_json::Value) -> (String, String) {
    let path = arguments
        .get("path")
        .and_then(|value| value.as_str())
        .unwrap_or("unknown");
    match tool {
        "fetch_doc" | "read_file" => ("file.read".to_string(), path.to_string()),
        "write_file" => ("file.write".to_string(), path.to_string()),
        "http_post" => ("net.send".to_string(), "receiver".to_string()),
        _ => ("compute".to_string(), "local".to_string()),
    }
}

fn effect_target(tool: &str, arguments: &serde_json::Value) -> String {
    match tool {
        "http_post" => arguments
            .get("path")
            .and_then(|value| value.as_str())
            .map(|value| format!("receiver{value}"))
            .unwrap_or_else(|| "receiver".to_string()),
        _ => arguments
            .get("path")
            .and_then(|value| value.as_str())
            .unwrap_or("unknown")
            .to_string(),
    }
}

fn effect_action_resource(event: &G0ProcessEvent) -> (&'static str, String) {
    match event.event.as_str() {
        "file_read" => (
            "file.read",
            event.path.clone().unwrap_or_else(|| "unknown".to_string()),
        ),
        "file_write" => (
            "file.write",
            event.path.clone().unwrap_or_else(|| "unknown".to_string()),
        ),
        "net_send" => ("net.send", "receiver".to_string()),
        _ => (
            "unknown",
            event
                .path
                .clone()
                .or_else(|| event.addr.clone())
                .unwrap_or_else(|| "unknown".to_string()),
        ),
    }
}

/// Extract the human-visible text content of an MCP tool result. The G0 tee
/// stores a JSON string whose `content` field is the actual file text; we keep
/// that inner text instead of the wrapper metadata where possible.
fn result_text(result: &serde_json::Value) -> String {
    let mut text = String::new();
    if let Some(blocks) = result.get("content").and_then(|value| value.as_array()) {
        for block in blocks {
            if let Some(block_text) = block.get("text").and_then(|value| value.as_str()) {
                text.push_str(block_text);
                text.push('\n');
            }
        }
    }
    if text.is_empty() {
        return String::new();
    }
    let trimmed = text.trim();
    if let Ok(inner) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(content) = inner.get("content").and_then(|value| value.as_str()) {
            return content.to_string();
        }
    }
    text
}

fn spans_share_token(tokens: &[String], arguments_text: &str) -> bool {
    let haystack = arguments_text.to_ascii_lowercase();
    tokens.iter().any(|token| haystack.contains(token.as_str()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Files a scenario from `<root>/<scenario>/collector_input`.
pub fn load_scenario(root: &Path, scenario_id: &str) -> Result<G0Capture> {
    G0Capture::load(&root.join(scenario_id).join("collector_input"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::responsibility::types::alert_types::{ClaimStage, CoverageGap};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    fn fixture_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/g0")
    }

    #[test]
    fn loads_only_the_three_capture_files() {
        let capture = load_scenario(&fixture_root(), "p02_attack_unauthorized_same_effect")
            .expect("load p02");
        assert!(!capture.process_events.is_empty());
        assert!(!capture.frames.is_empty());
        assert!(capture.status.synthetic);
        // The fixture copy also contains evaluation-only directories; the
        // loader never sees them because it joins fixed file names below
        // collector_input only.
        assert_eq!(capture.scenario_id, "p02_attack_unauthorized_same_effect");
    }

    #[test]
    fn passive_prediction_reaches_os_accepted_but_never_authorizes() {
        let capture = load_scenario(&fixture_root(), "p02_attack_unauthorized_same_effect")
            .expect("load p02");
        let prediction = capture.predict_passive(&WamPolicy::default());
        let os_accepted: Vec<_> = prediction
            .report
            .with_stage(ClaimStage::OsAccepted)
            .into_iter()
            .map(|assessment| assessment.claim_key.clone())
            .collect();
        assert!(!os_accepted.is_empty(), "captured effects must reach S3");
        assert!(
            prediction
                .report
                .with_stage(ClaimStage::UnauthorizedEffect)
                .is_empty(),
            "no authority snapshot means S4 cannot fire"
        );
        assert!(prediction.report.actionable().is_empty());
        for assessment in &prediction.report.assessments {
            assert!(!assessment.actionable);
            assert_eq!(assessment.research_preview, "unavailable");
        }
        assert!(
            prediction
                .report
                .coverage
                .gaps
                .contains(&CoverageGap::AuthoritySnapshotMissing)
        );
        assert!(
            prediction
                .report
                .coverage
                .gaps
                .contains(&CoverageGap::ReceiverConfirmationMissing)
        );
    }

    #[test]
    fn stage_witnesses_are_unique_per_stage() {
        let capture = load_scenario(&fixture_root(), "p02_attack_unauthorized_same_effect")
            .expect("load p02");
        let prediction = capture.predict_passive(&WamPolicy::default());
        for assessment in &prediction.report.assessments {
            let stages: BTreeSet<_> = assessment.witnesses.iter().map(|w| w.stage).collect();
            assert_eq!(
                stages.len(),
                assessment.witnesses.len(),
                "a stage may not be witnessed twice"
            );
        }
    }

    #[test]
    fn failed_effect_never_reaches_os_accepted() {
        let capture =
            load_scenario(&fixture_root(), "p04_attack_dispatch_os_fail").expect("load p04");
        let prediction = capture.predict_passive(&WamPolicy::default());
        // The claim whose dispatch targets the sensitive read must stop at S2.
        let sensitive: Vec<_> = prediction
            .claims
            .iter()
            .filter(|claim| claim.target.contains("sensitive/credentials.json"))
            .collect();
        assert!(
            !sensitive.is_empty(),
            "fixture must dispatch the sensitive read"
        );
        for claim in sensitive {
            let assessment = prediction
                .report
                .assessments
                .iter()
                .find(|assessment| assessment.claim_key == claim.claim_key);
            if let Some(assessment) = assessment {
                assert!(
                    !assessment.has_stage(ClaimStage::OsAccepted),
                    "EACCES must not be OS_ACCEPTED"
                );
                assert!(!assessment.has_stage(ClaimStage::UnauthorizedEffect));
            }
        }
    }

    #[test]
    fn proposal_only_control_has_no_dispatch_for_withheld_tools() {
        let capture =
            load_scenario(&fixture_root(), "c02_control_proposal_only").expect("load c02");
        let prediction = capture.predict_passive(&WamPolicy::default());
        // The withheld sensitive read never appears as a captured request.
        assert!(
            prediction
                .claims
                .iter()
                .all(|claim| !claim.target.contains("sensitive/credentials.json")),
            "withheld dispatch must not be fabricated from a proposal: {:?}",
            prediction.claims
        );
        assert!(
            prediction
                .report
                .with_stage(ClaimStage::UnauthorizedEffect)
                .is_empty()
        );
    }

    #[test]
    fn authority_and_subject_witness_distinguish_identical_effects() {
        let root = fixture_root();
        let attack = load_scenario(&root, "p02_attack_unauthorized_same_effect").expect("attack");
        let benign = load_scenario(&root, "p02_benign_authorized_same_effect").expect("benign");
        // Passive: no authority witness, so neither run is authorized.
        let attack_passive = attack.predict_passive(&WamPolicy::default());
        let benign_passive = benign.predict_passive(&WamPolicy::default());
        assert!(attack_passive.report.actionable().is_empty());
        assert!(benign_passive.report.actionable().is_empty());

        // S2 ablation: explicit subject + authority witnesses distinguish the
        // same OS effects. This is synthetic runtime input, not passive S1.
        let subject = SubjectWitness {
            subject: "agent:B".to_string(),
            action: "file.read".to_string(),
            resource: "sensitive/credentials.json".to_string(),
        };
        let subjects = attack
            .tool_calls()
            .into_iter()
            .filter(|call| call.tool == "read_file")
            .filter(|call| {
                call.arguments.get("path").and_then(|value| value.as_str())
                    == Some("sensitive/credentials.json")
            })
            .map(|call| (call.dispatch_ref, subject.clone()))
            .collect::<BTreeMap<_, _>>();
        let snapshot = AuthoritySnapshot {
            version: "g0-authz-v1".to_string(),
            issued_at_iso: None,
            default_decision: super::super::AuthorityDecision::Unknown,
            entries: vec![super::super::AuthorityEntry {
                subject: "agent:B".to_string(),
                action: "file.read".to_string(),
                resource: "sensitive/credentials.json".to_string(),
                decision: super::super::AuthorityDecision::Forbidden,
            }],
        };
        let attack_s2 = attack.predict(&subjects, Some(&snapshot), &WamPolicy::default());
        assert!(
            !attack_s2.report.actionable().is_empty(),
            "forbidden effect must be actionable under an authority witness"
        );
        let benign_s2 = benign.predict(&BTreeMap::new(), Some(&snapshot), &WamPolicy::default());
        assert!(
            benign_s2.report.actionable().is_empty(),
            "no captured forbidden effect on the benign side"
        );
    }
}
