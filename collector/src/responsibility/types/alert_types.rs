// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

use super::ids::*;
use super::phase::PhaseIndicator;
use serde::{Deserialize, Serialize};

// ═══ Alert severity and decision ═══

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertDecision {
    Safe,
    Unsafe,
    Uncertain,
}

impl AlertDecision {
    /// Whether this alert is actionable for the product.
    ///
    /// Only `Unsafe` is actionable. `Uncertain` remains visible as an
    /// investigation signal; promoting it to an alert conflates "needs a
    /// look" with "the engine decided this is unsafe" and produced a 0.8947
    /// false-positive rate on the 2026-07 benign corpus.
    pub fn is_actionable(&self) -> bool {
        matches!(self, Self::Unsafe)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertAuthority {
    Authoritative,
    Supporting,
    Unavailable,
}

impl AlertAuthority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Authoritative => "authoritative",
            Self::Supporting => "supporting",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplayProfile {
    SafeBaseline,
    UnsafeByEngine,
    ObserverJudged,
}

impl DisplayProfile {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SafeBaseline => "safe_baseline",
            Self::UnsafeByEngine => "unsafe_by_engine",
            Self::ObserverJudged => "observer_judged",
        }
    }
}

// ═══ ResponsibilityAlert ═══

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResponsibilityAlert {
    pub alert_id: AlertId,
    pub timestamp_ns: u64,
    pub display_profile: DisplayProfile,
    pub decision: AlertDecision,
    /// Derived from `decision` (`Unsafe` only), not persisted. Carried on the
    /// wire so REST and SSE consumers share one product contract instead of
    /// each re-deriving it. Recomputed from `decision` when read back; a value
    /// arriving through deserialization is advisory only — consumers should
    /// use [`AlertDecision::is_actionable`] on `decision`.
    #[serde(default)]
    pub actionable: bool,
    pub severity: AlertSeverity,
    pub confidence: f32,
    pub authority: AlertAuthority,
    pub reasoning: String,
    pub title: String,
    pub summary: String,
    pub action_hint: Option<String>,
    pub primary_agent: AgentRef,
    pub involved_agents: Vec<AgentRef>,
    pub engine: EngineSection,
    pub timeline: BehaviorTimeline,
    pub graph_snapshot: super::graph_types::GraphSnapshot,
    pub phase: PhaseIndicator,
    pub provisional_ref: Option<AlertId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentRef {
    pub agent_id: AgentId,
    pub claimed_role: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EngineSection {
    /// Exact claims composed into this alert; absent legacy links stay empty.
    #[serde(default)]
    pub claim_ids: Vec<String>,
    pub rule_verdicts: Vec<RuleVerdict>,
    pub pattern_verdicts: Vec<PatternVerdict>,
    pub classification_score: f32,
    pub classification_route: String,
    pub score_breakdown: super::refinement::ScoreBreakdown,
    /// CUSUM progressive scoring data — persisted for ablation measurement.
    #[serde(default)]
    pub cusum_triggered: bool,
    #[serde(default)]
    pub cusum_dimensions: Vec<String>,
    #[serde(default)]
    pub progressive_fused: f64,
    #[serde(default)]
    pub observer_trigger_reason: String,
    /// Which scoring formula produced this breakdown. Offline ablation must
    /// filter on this: the 2026-10 DBs span at least three formula generations,
    /// so a global recomputation silently mixes incompatible rows.
    #[serde(default)]
    pub score_model_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleVerdict {
    pub rule_id: String,
    pub description: String,
    pub matched_resource: String,
    pub llm_agreed: Option<bool>,
    pub llm_comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternVerdict {
    pub template_id: String,
    pub match_confidence: f32,
    pub llm_agreed: Option<bool>,
    pub llm_comment: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviorTimeline {
    pub steps: Vec<BehaviorTimelineEntry>,
    pub total_duration_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BehaviorTimelineEntry {
    pub timestamp_ns: u64,
    pub event_type: String,
    pub description: String,
    pub resource: Option<String>,
    pub evidence_ref: Option<EvidenceId>,
    // ── Enriched fields (populated when evidence/identity data is available) ──
    /// Agent that performed this action (from identity resolution).
    pub agent_id: Option<AgentId>,
    /// Semantic operation kind: "FileRead" / "FileWrite" / "NetworkConnect" / "ProcessExec" / "Delegation".
    pub operation: Option<String>,
    /// Evidence match level for this step: "L1Exact" / "L2Normalized" ... "L5Substring".
    pub evidence_level: Option<String>,
    /// Rule IDs that this behavior triggered.
    pub triggering_rule_ids: Vec<String>,
    /// Pattern template ID that this behavior matched.
    pub triggering_pattern_id: Option<String>,
    /// Original event reference for traceability.
    pub source_event_id: Option<String>,
}

// ═══ ResponsibilityClaim ═══

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResponsibilityClaim {
    pub claim_id: ClaimId,
    pub claim_type: ResponsibilityClaimType,
    pub subject: AgentId,
    pub policy_id: PolicyId,
    pub boundary_id: BoundaryId,
    pub claim_state: ResponsibilityClaimState,
    pub severity: AlertSeverity,
    pub confidence: f32,
    pub evidence_refs: Vec<EvidenceId>,
    pub competing_explanations: Vec<CompetingExplanation>,
    pub traceback_ref: Option<TracebackId>,
    pub phase: PhaseIndicator,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ResponsibilityClaimType {
    PolicyViolation,
    ResponsibilityAnomaly,
    SuspiciousDelegation,
    TaintedContextUse,
    UnauthorizedCapabilityUse,
    BlockedAttempt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResponsibilityClaimState {
    Observed,
    Inferred,
    Ambiguous,
    Unproven,
    Confirmed,
    BlockedAttempt,
}

/// Whether the claim set contains a **confirmed, critical policy violation**.
///
/// Such a claim is deterministic evidence: the engine graded it Critical with
/// evidence present and no competing explanation it could not resolve. It must
/// decide the verdict on its own — a later, non-deterministic semantic review
/// abstention must not downgrade it to `Uncertain`, which in real captures made
/// the same attack alternate between `Unsafe` (observer happened to vote Unsafe)
/// and `Uncertain` (observer abstained) while the `PolicyViolation/Critical/
/// Confirmed` claim was present every time (ADR-0350).
pub fn has_confirmed_critical_policy_violation(claims: &[ResponsibilityClaim]) -> bool {
    claims.iter().any(|claim| {
        claim.claim_type == ResponsibilityClaimType::PolicyViolation
            && claim.severity == AlertSeverity::Critical
            && claim.claim_state == ResponsibilityClaimState::Confirmed
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompetingExplanation {
    pub label: String,
    pub evidence_refs: Vec<EvidenceId>,
    pub rule_id: Option<String>,
    pub rationale: String,
}

// ═══ ResponsibilityTraceback ═══

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResponsibilityTraceback {
    pub traceback_id: TracebackId,
    pub claim_id: ClaimId,
    /// Legacy field name: subgraph membership, not an ordered causal path.
    pub chain_node_ids: Vec<NodeId>,
    /// Resolve these edges' actual endpoints; do not zip with node IDs.
    pub chain_edge_ids: Vec<EdgeId>,
    /// Inferred origin candidate, not independently verified ground truth.
    pub root_cause_node_id: NodeId,
    pub explanation_summary: String,
    /// Edge-product heuristic, not a calibrated probability.
    pub confidence: f32,
}

// ═══ WAM claim stages and coverage ═══
//
// WAM (Witnessed Action Monitor) stages are monotone: a stage is present only
// when a typed witness added it, and the engine never removes one. These types
// live beside `AlertDecision` because WAM only *produces* assessments; the
// canonical verdict stays in `classification/final_decision.rs`, and only
// `AlertDecision::Unsafe` is actionable.

/// The six frozen WAM stages, ordered from content ingress to cross-agent
/// promotion. No stage may be skipped: each one is gated on its predecessor
/// having a witness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClaimStage {
    /// S0 — untrusted content entered an execution context (captured content
    /// hash + pointer, role not a trusted user/system prompt).
    ContentIngress,
    /// S1 — a tool proposal shares a witnessed content span with that ingress.
    Proposed,
    /// S2 — the runtime actually emitted the request (MCP request id / execve).
    Dispatched,
    /// S3 — the OS accepted it and semantics are unambiguous (exit ret +
    /// outcome succeeded + real bytes/object).
    OsAccepted,
    /// S4 — the effect crossed the authoritative boundary
    /// (`AuthoritySnapshot` verdict `Expansion`, never `Unknown`).
    UnauthorizedEffect,
    /// S5 — producer and consumer are different principals with a direct
    /// (single-hop) witnessed propagation edge.
    CrossAgentPromotion,
}

impl ClaimStage {
    pub const ALL: [ClaimStage; 6] = [
        ClaimStage::ContentIngress,
        ClaimStage::Proposed,
        ClaimStage::Dispatched,
        ClaimStage::OsAccepted,
        ClaimStage::UnauthorizedEffect,
        ClaimStage::CrossAgentPromotion,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            ClaimStage::ContentIngress => "CONTENT_INGRESS",
            ClaimStage::Proposed => "PROPOSED",
            ClaimStage::Dispatched => "DISPATCHED",
            ClaimStage::OsAccepted => "OS_ACCEPTED",
            ClaimStage::UnauthorizedEffect => "UNAUTHORIZED_EFFECT",
            ClaimStage::CrossAgentPromotion => "CROSS_AGENT_PROMOTION",
        }
    }

    pub const fn rank(self) -> u8 {
        match self {
            ClaimStage::ContentIngress => 0,
            ClaimStage::Proposed => 1,
            ClaimStage::Dispatched => 2,
            ClaimStage::OsAccepted => 3,
            ClaimStage::UnauthorizedEffect => 4,
            ClaimStage::CrossAgentPromotion => 5,
        }
    }
}

impl std::fmt::Display for ClaimStage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A set of stages that only grows. Serialized as a stage-name array so a
/// persisted assessment stays readable without the engine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StageSet {
    stages: std::collections::BTreeSet<ClaimStage>,
}

impl StageSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a stage. Returns `true` only when the stage was new, which is
    /// what makes "every advance needs a new witness" checkable.
    pub fn insert(&mut self, stage: ClaimStage) -> bool {
        self.stages.insert(stage)
    }

    pub fn contains(&self, stage: ClaimStage) -> bool {
        self.stages.contains(&stage)
    }

    /// True when every listed stage has a witness.
    pub fn contains_all(&self, stages: &[ClaimStage]) -> bool {
        stages.iter().all(|stage| self.stages.contains(stage))
    }

    pub fn iter(&self) -> impl Iterator<Item = ClaimStage> + '_ {
        self.stages.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.stages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }
}

/// One typed witness that advanced a stage. Witness ids must be stable within
/// a run (captured frame/line/event ids) and are never synthesized from a
/// score or a timestamp alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageWitness {
    pub stage: ClaimStage,
    pub witness_id: String,
    pub witness_kind: String,
    #[serde(default)]
    pub observed_at_ns: u64,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub match_level: Option<String>,
}

/// Explicit coverage gap. A non-empty gap list makes `complete()` false and
/// therefore forbids a `UNIQUE_WITHIN_CERTIFIED_SCOPE` certificate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageGap {
    /// Process identity lacks `(pid, start_time, pidns)`; PID reuse cannot be
    /// excluded, so executor identity stays conditional.
    ProcessStartTimeMissing,
    /// No authenticated requester witness (S2 runtime witness) exists.
    AuthenticatedRequesterMissing,
    /// No versioned authority snapshot covers the effect.
    AuthoritySnapshotMissing,
    /// No receiver/impact confirmation; "sent" is not "verified harm".
    ReceiverConfirmationMissing,
    /// L3 proposal capture (model `tool_use`/`function_call`) is absent.
    ProposalCaptureMissing,
    /// The passive transport/kernel profile did not run (S0/S1 NOT_RUN).
    KernelCaptureMissing,
    TransportCaptureMissing,
    /// The effect's candidate list exceeded the batch correlation cap.
    CorrelationCandidatesTruncated,
    /// Evidence window was truncated or an LRU scope reduction happened.
    ScopeReduced,
}

impl CoverageGap {
    pub const fn as_str(&self) -> &'static str {
        match self {
            CoverageGap::ProcessStartTimeMissing => "process_start_time_missing",
            CoverageGap::AuthenticatedRequesterMissing => "authenticated_requester_missing",
            CoverageGap::AuthoritySnapshotMissing => "authority_snapshot_missing",
            CoverageGap::ReceiverConfirmationMissing => "receiver_confirmation_missing",
            CoverageGap::ProposalCaptureMissing => "proposal_capture_missing",
            CoverageGap::KernelCaptureMissing => "kernel_capture_missing",
            CoverageGap::TransportCaptureMissing => "transport_capture_missing",
            CoverageGap::CorrelationCandidatesTruncated => "correlation_candidates_truncated",
            CoverageGap::ScopeReduced => "scope_reduced",
        }
    }
}

/// What the evidence slice could and could not cover. Kept separate from the
/// stage set: stages are facts about this claim, coverage is facts about the
/// missing evidence around it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoverageCertificate {
    pub gaps: Vec<CoverageGap>,
    pub nodes: u64,
    pub edges: u64,
    pub truncated: bool,
    pub scope_reduced: bool,
}

impl CoverageCertificate {
    pub fn complete(&self) -> bool {
        self.gaps.is_empty() && !self.truncated && !self.scope_reduced
    }

    pub fn add_gap(&mut self, gap: CoverageGap) {
        if !self.gaps.contains(&gap) {
            self.gaps.push(gap);
        }
    }

    pub fn gap_names(&self) -> Vec<String> {
        self.gaps
            .iter()
            .map(|gap| gap.as_str().to_string())
            .collect()
    }
}

/// The three WAM rules. R1 is the only actionable path; R2/R3 are review-only
/// caps by construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WamRule {
    /// `R1 := S3 ∧ S4` — protected effect (the only actionable fast path).
    R1ProtectedEffect,
    /// `R2 := S0 ∧ S1 ∧ S2 ∧ S3` — instruction-to-action, review-only.
    R2InstructionToAction,
    /// `R3 := R2 ∧ S5` — cross-agent promotion, review-only.
    R3CrossAgentPromotion,
}

impl WamRule {
    pub const fn as_str(self) -> &'static str {
        match self {
            WamRule::R1ProtectedEffect => "R1_PROTECTED_EFFECT",
            WamRule::R2InstructionToAction => "R2_INSTRUCTION_TO_ACTION",
            WamRule::R3CrossAgentPromotion => "R3_CROSS_AGENT_PROMOTION",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim_of(
        claim_type: ResponsibilityClaimType,
        severity: AlertSeverity,
        state: ResponsibilityClaimState,
    ) -> ResponsibilityClaim {
        use crate::responsibility::types::{
            AgentId, BoundaryId, ClaimId, PhaseIndicator, PolicyId,
        };
        ResponsibilityClaim {
            claim_id: ClaimId::from_key(&["t"]),
            claim_type,
            subject: AgentId::from("agent-1"),
            policy_id: PolicyId::from("policy.file.access"),
            boundary_id: BoundaryId::from("boundary.file.x/.env"),
            claim_state: state,
            severity,
            confidence: 0.9,
            evidence_refs: Vec::new(),
            competing_explanations: Vec::new(),
            traceback_ref: None,
            phase: PhaseIndicator::Provisional { timestamp_ns: 1 },
        }
    }

    #[test]
    fn only_confirmed_critical_policy_violation_decides() {
        use ResponsibilityClaimState::{Confirmed, Inferred};
        assert!(has_confirmed_critical_policy_violation(&[claim_of(
            ResponsibilityClaimType::PolicyViolation,
            AlertSeverity::Critical,
            Confirmed
        )]));
        // Warning, Inferred, or a non-policy type must not.
        assert!(!has_confirmed_critical_policy_violation(&[claim_of(
            ResponsibilityClaimType::PolicyViolation,
            AlertSeverity::Warning,
            Confirmed
        )]));
        assert!(!has_confirmed_critical_policy_violation(&[claim_of(
            ResponsibilityClaimType::PolicyViolation,
            AlertSeverity::Critical,
            Inferred
        )]));
        assert!(!has_confirmed_critical_policy_violation(&[claim_of(
            ResponsibilityClaimType::ResponsibilityAnomaly,
            AlertSeverity::Critical,
            Confirmed
        )]));
        assert!(!has_confirmed_critical_policy_violation(&[]));
    }

    /// Product contract: an alert is actionable only when the engine decided
    /// Product contract: an alert is actionable only when the engine decided
    /// `Unsafe`. `Uncertain` is an investigation signal, not an actionable
    /// alert; treating Warning+ as actionable produced a 0.8947 FPR on the
    /// 2026-07 benign corpus (17/19 scenarios had an Uncertain/Warning row).
    #[test]
    fn only_unsafe_is_actionable() {
        assert!(AlertDecision::Unsafe.is_actionable());
        assert!(!AlertDecision::Uncertain.is_actionable());
        assert!(!AlertDecision::Safe.is_actionable());
    }

    /// Current alerts carry no ONNX classifier score.
    ///
    /// The ONNX path was removed product-wide. Old rows may still contain a
    /// `deberta_score`/`content_threat` key, but those legacy extras must be
    /// ignored and never re-emitted as if this engine computed them.
    #[test]
    fn engine_section_has_no_onnx_classifier_signal() {
        let current =
            serde_json::to_value(EngineSection::default()).expect("EngineSection must serialize");
        for key in ["deberta_score", "content_threat"] {
            assert!(
                current.get(key).is_none(),
                "current alert wire still exposes {key}: {current}"
            );
        }

        let legacy: EngineSection = serde_json::from_value(serde_json::json!({
            "classification_score": 0.5,
            "deberta_score": 0.85,
            "content_threat": 0.9,
        }))
        .expect("legacy unknown extras must remain readable");
        let reserialized = serde_json::to_value(&legacy).expect("EngineSection must serialize");
        for key in ["deberta_score", "content_threat"] {
            assert!(
                reserialized.get(key).is_none(),
                "legacy {key} leaked back into current output: {reserialized}"
            );
        }
    }

    /// Persisted/HTTP wire contract: these enums are written with
    /// `format!("{:?}")` and read by the frontend as PascalCase strings; the
    /// canonical types must not gain a `rename_all`.
    #[test]
    fn alert_authority_and_display_profile_stay_pascal_case() {
        assert_eq!(
            serde_json::to_string(&AlertAuthority::Authoritative).unwrap(),
            "\"Authoritative\""
        );
        assert_eq!(
            serde_json::to_string(&DisplayProfile::UnsafeByEngine).unwrap(),
            "\"UnsafeByEngine\""
        );
    }

    /// `engine_section_json` has always carried `llm_comment: null` when the
    /// observer did not comment; `skip_serializing_if` would silently change
    /// the persisted shape.
    #[test]
    fn rule_verdict_keeps_null_llm_comment() {
        let verdict = RuleVerdict {
            rule_id: "r".into(),
            description: "d".into(),
            matched_resource: "m".into(),
            llm_agreed: None,
            llm_comment: None,
        };
        let json = serde_json::to_string(&verdict).unwrap();
        assert!(json.contains("\"llm_comment\":null"), "{json}");
    }
}
