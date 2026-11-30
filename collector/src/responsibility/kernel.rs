// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Attribution kernel contract (ADR-0027 M1).
//!
//! This module freezes the *interface* a single online attribution kernel must
//! expose before any production path switches to it. It reuses the existing
//! typed evidence and projection types (`WamFact`, `Assessment`,
//! `CoverageCertificate`, `CersCertificate`) — there is no second DTO, no
//! second database and no API change.
//!
//! # Contract invariants
//!
//! 1. **Monotone revisions** — a claim's revision only grows. Re-ingesting the
//!    same fact is a no-op (`Duplicate`); a fact that arrives before the
//!    captured-order watermark is rejected (`BeforeWatermark`) rather than
//!    silently reordered. A reorder buffer is an explicit M2 gap.
//! 2. **No stage without a witness** — every stage transition comes from the
//!    WAM engine's typed witness gate; the kernel adds no inference.
//! 3. **No actionable without authority** — with no certified
//!    `AuthoritySnapshot`, `actionable` stays false and
//!    `UNAUTHORIZED_EFFECT` is unreachable. `live_actionable` is a hard
//!    constant, not a threshold.
//! 4. **Idempotent close** — `close(watermark)` freezes one `KernelClose`;
//!    calling it again returns an identical value and cannot advance or mutate
//!    state. `ingest` after close returns `KernelClosed`.
//! 5. **Coverage first** — every snapshot/close carries a
//!    `CoverageCertificate`; missing witnesses are enumerated, never replaced
//!    by zero. An empty slice abstains (`Unsupported`) instead of reporting a
//!    clean run.
//! 6. **Deterministic** — same sorted evidence, policy and capture profile
//!    produce the same snapshot/close. The equivalence harness
//!    (`tests/kernel_equivalence.rs`) compares this against the batch
//!    `wam::evaluate` oracle for the G0 fixtures.
//!
//! # Legacy classification/claim path
//!
//! M1 deliberately does **not** wrap the legacy phase-1 classification /
//! phase-2 claim path: that path needs the `AnalysisCheckpoint`, frozen graph
//! inputs and the graph/claims builders, whose state contract is runtime-scale's
//! M0 work. A fake facade would hide the exact semantic gap this ADR exists to
//! measure. The shadow helper below therefore compares the WAM/CERS kernel with
//! the WAM batch oracle only; legacy claim/verdict equivalence is gated on M0
//! and scheduled for M2/M3.
//!
//! The shadow helper is **not wired into the production runtime** (M1 keeps the
//! current path authoritative). `tests/kernel_equivalence.rs` checks that
//! `runtime/runtime.rs` does not reference this module yet.

use crate::responsibility::cers::{
    CersBudget, CersCertificate, CersOutcome, CersRequest, CersSummary, certify, graph_from_report,
    summarize,
};
use crate::responsibility::types::RecentSet;
use crate::responsibility::types::alert_types::{CoverageCertificate, CoverageGap};
use crate::responsibility::wam::{
    Assessment, AuthoritySnapshot, CaptureProfile, WamEngine, WamFact, WamInput, WamPolicy,
    WamReport, evaluate,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub const KERNEL_SCHEMA: &str = "mtl-attribution-kernel/1";

// ── Revisions and watermarks ──────────────────────────────────────────────

/// Monotone kernel commit count. It only moves forward on accepted evidence.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Revision(pub u64);

/// The kernel's frozen position. `capture_order` is the deterministic evidence
/// order the batch oracle sorts by (`WamFact::order`), not wall-clock time; it
/// is the only ordering key that makes online and batch replay comparable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watermark {
    pub capture_order: u64,
    pub event_time_ns: Option<u64>,
    pub revision: Revision,
}

impl Watermark {
    /// Advance to at least `other` (never backwards).
    pub fn merge(self, other: Watermark) -> Self {
        Self {
            capture_order: self.capture_order.max(other.capture_order),
            event_time_ns: match (self.event_time_ns, other.event_time_ns) {
                (Some(left), Some(right)) => Some(left.max(right)),
                (Some(left), None) => Some(left),
                (None, Some(right)) => Some(right),
                (None, None) => None,
            },
            revision: self.revision.max(other.revision),
        }
    }
}

// ── Ingest / close results ────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum IngestOutcome {
    /// Evidence was accepted and the watermark advanced. `advanced_claim` is
    /// set when a new witness advanced that claim's stage set.
    Applied {
        watermark: Watermark,
        advanced_claim: Option<String>,
    },
    /// Same witness id was already applied; state did not change.
    Duplicate,
    /// `capture_order` is older than the watermark. The kernel does not
    /// reorder (M2 gap: bounded reorder buffer).
    BeforeWatermark,
    /// Evidence arrived after `close()` froze the kernel.
    KernelClosed,
    /// Malformed evidence (missing witness id). Rejected, never guessed.
    Rejected { reason: String },
}

impl IngestOutcome {
    pub fn is_applied(&self) -> bool {
        matches!(self, IngestOutcome::Applied { .. })
    }

    pub fn changed_state(&self) -> bool {
        matches!(
            self,
            IngestOutcome::Applied {
                advanced_claim: Some(_),
                ..
            }
        )
    }
}

/// Why the kernel cannot make a unique/actionable statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum KernelAbstention {
    /// Assessments exist and no competing/unsupported certificate blocks them.
    None,
    /// No unique explanation is certified; `missing_evidence` lists the exact
    /// witnesses that would discriminate.
    Unsupported { missing_evidence: Vec<String> },
    /// Competing explanations differ on a decision-relevant role.
    Ambiguous,
    /// The bounded CERS budget was exhausted.
    BudgetExhausted,
}

impl KernelAbstention {}

/// Provisional read model at any point during a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KernelSnapshot {
    pub schema: String,
    pub run_id: String,
    pub watermark: Watermark,
    pub closed: bool,
    pub assessments: Vec<Assessment>,
    /// Claim key → last assessment revision. Only grows.
    pub revisions: BTreeMap<String, Revision>,
    pub coverage: CoverageCertificate,
    pub abstention: KernelAbstention,
    pub staged_claims: u64,
    pub unstaged_facts: u64,
    pub evicted_claims: u64,
}

impl Default for KernelSnapshot {
    fn default() -> Self {
        Self {
            schema: KERNEL_SCHEMA.to_string(),
            run_id: String::new(),
            watermark: Watermark::default(),
            closed: false,
            assessments: Vec::new(),
            revisions: BTreeMap::new(),
            coverage: CoverageCertificate::default(),
            abstention: KernelAbstention::Unsupported {
                missing_evidence: Vec::new(),
            },
            staged_claims: 0,
            unstaged_facts: 0,
            evicted_claims: 0,
        }
    }
}

impl KernelSnapshot {
    pub fn claim_keys(&self) -> Vec<&str> {
        self.assessments
            .iter()
            .map(|assessment| assessment.claim_key.as_str())
            .collect()
    }

    pub fn assessment(&self, claim_key: &str) -> Option<&Assessment> {
        self.assessments
            .iter()
            .find(|assessment| assessment.claim_key == claim_key)
    }

    pub fn actionable_claims(&self) -> Vec<&Assessment> {
        self.assessments
            .iter()
            .filter(|assessment| assessment.actionable)
            .collect()
    }

    pub fn stage_names(&self, claim_key: &str) -> Option<Vec<&'static str>> {
        self.assessment(claim_key)
            .map(|assessment| assessment.stage_names())
    }
}

/// Frozen read model returned by `close()`. It also carries the bounded CERS
/// certificates; the provisional snapshot deliberately does not (cheap reads).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KernelClose {
    pub schema: String,
    pub snapshot: KernelSnapshot,
    pub certificates: Vec<CersCertificate>,
    pub certificate_summary: CersSummary,
    pub abstention: KernelAbstention,
    pub closed_at: Watermark,
}

impl Default for KernelClose {
    fn default() -> Self {
        Self {
            schema: KERNEL_SCHEMA.to_string(),
            snapshot: KernelSnapshot::default(),
            certificates: Vec::new(),
            certificate_summary: CersSummary::default(),
            abstention: KernelAbstention::Unsupported {
                missing_evidence: Vec::new(),
            },
            closed_at: Watermark::default(),
        }
    }
}

// ── Kernel trait ──────────────────────────────────────────────────────────

/// The single attribution-kernel contract (ADR-0027 §4 M1).
///
/// Implementations must be deterministic for the same evidence sequence and
/// must never fabricate a stage, authority verdict or coverage.
pub trait AttributionKernel {
    /// Ingest one typed evidence fact. Evidence is a `WamFact` (the same type
    /// the WAM/CERS batch projection and the live runtime already use).
    fn ingest(&mut self, evidence: WamFact) -> IngestOutcome;

    /// Current position; only moves forward.
    fn watermark(&self) -> Watermark;

    /// Cheap provisional read model (no CERS certificates).
    fn snapshot(&self) -> KernelSnapshot;

    /// Freeze the kernel at a watermark. Idempotent: the first call wins and
    /// later calls return an identical value.
    fn close(&mut self, watermark: Watermark) -> KernelClose;

    fn is_closed(&self) -> bool;
}

// ── WAM/CERS adapter (first kernel implementation) ────────────────────────

/// WAM/CERS bound into the kernel contract.
///
/// This is a thin state machine over the existing `WamEngine`: no behavior
/// change, no extra inference. `authority = None` (live captures) keeps the
/// kernel review-only and makes `UNAUTHORIZED_EFFECT` unreachable.
#[derive(Debug, Clone)]
pub struct WamCersKernel {
    run_id: String,
    policy: WamPolicy,
    capture: CaptureProfile,
    authority: Option<AuthoritySnapshot>,
    budget: CersBudget,
    engine: WamEngine,
    watermark: Watermark,
    applied_facts: u64,
    /// Recent `(claim_key, fact_id)` pairs. Bounded because the capture-order
    /// watermark already rejects anything older than this window; keeping the
    /// whole run made memory grow with every applied fact (3.0GB at 10M).
    seen_facts: RecentSet<(String, String)>,
    closed: Option<KernelClose>,
}

/// Several times the default actor capacity (16,384) so duplicate facts that
/// are still in flight are always recognized. Older duplicates are rejected by
/// the watermark before they reach the set.
const SEEN_FACTS_CAPACITY: usize = 65_536;

impl WamCersKernel {
    pub fn new(run_id: impl Into<String>, capture: CaptureProfile, policy: WamPolicy) -> Self {
        let run_id = run_id.into();
        let engine = WamEngine::new(policy.clone())
            .with_capture(capture)
            .with_run_id(run_id.clone());
        Self {
            run_id,
            policy,
            capture,
            authority: None,
            budget: CersBudget::default(),
            engine,
            watermark: Watermark::default(),
            applied_facts: 0,
            seen_facts: RecentSet::new(SEEN_FACTS_CAPACITY),
            closed: None,
        }
    }

    pub fn with_authority(mut self, authority: AuthoritySnapshot) -> Self {
        self.authority = Some(authority.clone());
        self.engine = self.engine.with_authority(authority);
        self
    }

    /// Update the capture profile for future facts/publications. Sources can
    /// become visible after the actor was spawned; CERS must not keep an
    /// earlier "transport missing" profile forever.
    pub fn set_capture(&mut self, capture: CaptureProfile) {
        self.capture = capture;
        self.engine.set_capture(capture);
    }

    pub fn with_budget(mut self, budget: CersBudget) -> Self {
        self.budget = budget;
        self
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn capture(&self) -> CaptureProfile {
        self.capture
    }

    pub fn policy(&self) -> &WamPolicy {
        &self.policy
    }

    pub fn applied_facts(&self) -> u64 {
        self.applied_facts
    }

    fn snapshot_from_report(&self, report: &WamReport, closed: bool) -> KernelSnapshot {
        let revisions = report
            .assessments
            .iter()
            .map(|assessment| (assessment.claim_key.clone(), Revision(assessment.revision)))
            .collect();
        KernelSnapshot {
            schema: KERNEL_SCHEMA.to_string(),
            run_id: self.run_id.clone(),
            watermark: self.watermark,
            closed,
            assessments: report.assessments.clone(),
            revisions,
            coverage: report.coverage.clone(),
            abstention: snapshot_abstention(report),
            staged_claims: report.staged_claims,
            unstaged_facts: report.unstaged_facts,
            evicted_claims: report.evicted_claims,
        }
    }
}

impl AttributionKernel for WamCersKernel {
    fn ingest(&mut self, evidence: WamFact) -> IngestOutcome {
        if self.closed.is_some() {
            return IngestOutcome::KernelClosed;
        }
        if evidence.fact_id.is_empty() {
            return IngestOutcome::Rejected {
                reason: "missing_fact_id".to_string(),
            };
        }
        // Anything older than the watermark was already applied or is
        // out-of-order; it cannot advance state, so reject it before touching
        // the bounded dedupe window.
        if evidence.order < self.watermark.capture_order {
            return IngestOutcome::BeforeWatermark;
        }
        // Dedupe is claim-scoped: the batch oracle ingests one witness id per
        // claim, and G0 reuses an ingress fact id across claims that consume the
        // same captured span. A global id set would silently drop the second
        // claim's evidence.
        if !self
            .seen_facts
            .insert((evidence.claim_key.clone(), evidence.fact_id.clone()))
        {
            return IngestOutcome::Duplicate;
        }
        let advanced_claim = self
            .engine
            .ingest(evidence.clone())
            .map(|assessment| assessment.claim_key);
        self.applied_facts = self.applied_facts.saturating_add(1);
        self.watermark = Watermark {
            capture_order: self.watermark.capture_order.max(evidence.order),
            event_time_ns: Some(
                self.watermark
                    .event_time_ns
                    .unwrap_or(evidence.observed_at_ns)
                    .max(evidence.observed_at_ns),
            ),
            revision: Revision(self.applied_facts),
        };
        IngestOutcome::Applied {
            watermark: self.watermark,
            advanced_claim,
        }
    }

    fn watermark(&self) -> Watermark {
        self.watermark
    }

    fn snapshot(&self) -> KernelSnapshot {
        let report = self.engine.snapshot();
        self.snapshot_from_report(&report, false)
    }

    fn close(&mut self, watermark: Watermark) -> KernelClose {
        self.close_with_truncated_effects(watermark, &HashSet::new())
    }

    fn is_closed(&self) -> bool {
        self.closed.is_some()
    }
}

impl WamCersKernel {
    pub(crate) fn close_with_truncated_effects(
        &mut self,
        watermark: Watermark,
        truncated_effects: &HashSet<String>,
    ) -> KernelClose {
        if let Some(closed) = &self.closed {
            return closed.clone();
        }
        // Closing can only advance the watermark; it never rewinds evidence.
        self.watermark = self.watermark.merge(watermark);
        let report = self.engine.snapshot();
        let graph = graph_from_report(&report);
        let mut certificates = Vec::new();
        for assessment in &report.assessments {
            for witness in &assessment.witnesses {
                if witness.stage
                    != crate::responsibility::types::alert_types::ClaimStage::OsAccepted
                {
                    continue;
                }
                let anchor = format!("node:{}", witness.witness_id);
                if graph.node(&anchor).is_none() {
                    continue;
                }
                let mut coverage = report.coverage.clone();
                if truncated_effects.contains(&witness.witness_id) {
                    coverage.add_gap(CoverageGap::CorrelationCandidatesTruncated);
                }
                certificates.push(certify(CersRequest {
                    graph: &graph,
                    anchor_node: &anchor,
                    claim_key: &assessment.claim_key,
                    authority: self.authority.as_ref(),
                    coverage,
                    budget: self.budget,
                    stages: assessment.stages.clone(),
                }));
            }
        }
        certificates.sort_by(|left, right| {
            left.claim_key
                .cmp(&right.claim_key)
                .then(left.anchor_node.cmp(&right.anchor_node))
        });
        let snapshot = self.snapshot_from_report(&report, true);
        let close = KernelClose {
            schema: KERNEL_SCHEMA.to_string(),
            snapshot,
            certificate_summary: summarize(&certificates),
            abstention: close_abstention(&report.coverage, &certificates),
            certificates,
            closed_at: self.watermark,
        };
        self.closed = Some(close.clone());
        close
    }
}

fn snapshot_abstention(report: &WamReport) -> KernelAbstention {
    if report.assessments.is_empty() {
        KernelAbstention::Unsupported {
            missing_evidence: report.coverage.gap_names(),
        }
    } else {
        KernelAbstention::None
    }
}

fn close_abstention(
    coverage: &CoverageCertificate,
    certificates: &[CersCertificate],
) -> KernelAbstention {
    if certificates.is_empty() {
        let mut missing = coverage.gap_names();
        if missing.is_empty() {
            missing.push("observed_effect_witness".to_string());
        }
        return KernelAbstention::Unsupported {
            missing_evidence: missing,
        };
    }
    if certificates
        .iter()
        .any(|certificate| certificate.result == CersOutcome::BudgetExhausted)
    {
        return KernelAbstention::BudgetExhausted;
    }
    if certificates
        .iter()
        .any(|certificate| certificate.result == CersOutcome::AbstainAmbiguous)
    {
        return KernelAbstention::Ambiguous;
    }
    if certificates
        .iter()
        .any(|certificate| certificate.result == CersOutcome::UniqueWithinCertifiedScope)
    {
        return KernelAbstention::None;
    }
    let mut missing: BTreeSet<String> = coverage.gap_names().into_iter().collect();
    for certificate in certificates {
        for value in &certificate.missing_evidence {
            missing.insert(value.clone());
        }
    }
    KernelAbstention::Unsupported {
        missing_evidence: missing.into_iter().collect(),
    }
}

// ── Shadow equivalence helper (NOT wired into production) ─────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StageDiff {
    pub claim_key: String,
    pub batch: Vec<String>,
    pub kernel: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActionableDiff {
    pub claim_key: String,
    pub batch: bool,
    pub kernel: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RevisionDiff {
    pub claim_key: String,
    pub batch: Revision,
    pub kernel: Revision,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoverageDiff {
    pub field: String,
    pub batch: String,
    pub kernel: String,
}

/// Field-level difference between the batch WAM oracle and a kernel snapshot.
///
/// `identical` covers exactly the M1 required fields: claim keys, per-claim
/// stages, actionable flags and coverage. Revision differences are reported
/// separately (monotonicity is the requirement; equality is expected on the G0
/// fixtures and asserted by the harness).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KernelDiff {
    pub missing_in_kernel: Vec<String>,
    pub missing_in_batch: Vec<String>,
    pub stage_diffs: Vec<StageDiff>,
    pub actionable_diffs: Vec<ActionableDiff>,
    pub revision_diffs: Vec<RevisionDiff>,
    pub coverage_diffs: Vec<CoverageDiff>,
    pub identical: bool,
}

impl KernelDiff {
    pub fn is_empty(&self) -> bool {
        self.identical
            && self.missing_in_kernel.is_empty()
            && self.missing_in_batch.is_empty()
            && self.stage_diffs.is_empty()
            && self.actionable_diffs.is_empty()
            && self.coverage_diffs.is_empty()
    }

    pub fn summary(&self) -> String {
        format!(
            "identical={} missing_in_kernel={} missing_in_batch={} stage_diffs={} \
             actionable_diffs={} revision_diffs={} coverage_diffs={}",
            self.identical,
            self.missing_in_kernel.len(),
            self.missing_in_batch.len(),
            self.stage_diffs.len(),
            self.actionable_diffs.len(),
            self.revision_diffs.len(),
            self.coverage_diffs.len()
        )
    }
}

fn coverage_strings(coverage: &CoverageCertificate) -> (Vec<String>, bool, bool, u64, u64) {
    (
        coverage.gap_names(),
        coverage.truncated,
        coverage.scope_reduced,
        coverage.nodes,
        coverage.edges,
    )
}

/// Compare a batch `WamReport` oracle against a kernel snapshot.
pub fn diff_snapshot(batch: &WamReport, kernel: &KernelSnapshot) -> KernelDiff {
    let batch_claims: BTreeMap<&str, &Assessment> = batch
        .assessments
        .iter()
        .map(|assessment| (assessment.claim_key.as_str(), assessment))
        .collect();
    let kernel_claims: BTreeMap<&str, &Assessment> = kernel
        .assessments
        .iter()
        .map(|assessment| (assessment.claim_key.as_str(), assessment))
        .collect();
    let mut diff = KernelDiff {
        missing_in_kernel: batch_claims
            .keys()
            .filter(|claim| !kernel_claims.contains_key(*claim))
            .map(|claim| (*claim).to_string())
            .collect(),
        missing_in_batch: kernel_claims
            .keys()
            .filter(|claim| !batch_claims.contains_key(*claim))
            .map(|claim| (*claim).to_string())
            .collect(),
        ..KernelDiff::default()
    };
    for (claim_key, batch_assessment) in &batch_claims {
        let Some(kernel_assessment) = kernel_claims.get(claim_key) else {
            continue;
        };
        let batch_stages: Vec<String> = batch_assessment
            .stage_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        let kernel_stages: Vec<String> = kernel_assessment
            .stage_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        if batch_stages != kernel_stages {
            diff.stage_diffs.push(StageDiff {
                claim_key: (*claim_key).to_string(),
                batch: batch_stages,
                kernel: kernel_stages,
            });
        }
        if batch_assessment.actionable != kernel_assessment.actionable {
            diff.actionable_diffs.push(ActionableDiff {
                claim_key: (*claim_key).to_string(),
                batch: batch_assessment.actionable,
                kernel: kernel_assessment.actionable,
            });
        }
        let batch_revision = Revision(batch_assessment.revision);
        let kernel_revision = kernel
            .revisions
            .get(*claim_key)
            .copied()
            .unwrap_or_default();
        if batch_revision != kernel_revision {
            diff.revision_diffs.push(RevisionDiff {
                claim_key: (*claim_key).to_string(),
                batch: batch_revision,
                kernel: kernel_revision,
            });
        }
    }
    let (batch_gaps, batch_truncated, batch_scope, batch_nodes, batch_edges) =
        coverage_strings(&batch.coverage);
    let (kernel_gaps, kernel_truncated, kernel_scope, kernel_nodes, kernel_edges) =
        coverage_strings(&kernel.coverage);
    if batch_gaps != kernel_gaps {
        diff.coverage_diffs.push(CoverageDiff {
            field: "gaps".to_string(),
            batch: batch_gaps.join(","),
            kernel: kernel_gaps.join(","),
        });
    }
    for (field, batch_value, kernel_value) in [
        (
            "truncated",
            batch_truncated.to_string(),
            kernel_truncated.to_string(),
        ),
        (
            "scope_reduced",
            batch_scope.to_string(),
            kernel_scope.to_string(),
        ),
        ("nodes", batch_nodes.to_string(), kernel_nodes.to_string()),
        ("edges", batch_edges.to_string(), kernel_edges.to_string()),
    ] {
        if batch_value != kernel_value {
            diff.coverage_diffs.push(CoverageDiff {
                field: field.to_string(),
                batch: batch_value,
                kernel: kernel_value,
            });
        }
    }
    diff.identical = diff.missing_in_kernel.is_empty()
        && diff.missing_in_batch.is_empty()
        && diff.stage_diffs.is_empty()
        && diff.actionable_diffs.is_empty()
        && diff.coverage_diffs.is_empty();
    diff
}

/// Batch and kernel side-by-side run report for one deterministic evidence
/// sequence. Not wired into production: M1 keeps the current path
/// authoritative and this helper exists for the shadow/equivalence harness.
#[derive(Debug, Clone)]
pub struct ShadowReport {
    pub run_id: String,
    pub capture: CaptureProfile,
    pub batch: WamReport,
    pub kernel_snapshot: KernelSnapshot,
    pub kernel_close: KernelClose,
    pub diff: KernelDiff,
    pub ingest: Vec<IngestOutcome>,
}

impl ShadowReport {
    pub fn is_equivalent(&self) -> bool {
        self.diff.is_empty()
    }
}

/// Run the batch WAM oracle and the kernel on the same sorted evidence and
/// compare their snapshots. No precomputed evaluation data is read here:
/// the caller supplies only captured facts.
pub fn shadow_compare(
    facts: &[WamFact],
    run_id: &str,
    capture: CaptureProfile,
    policy: &WamPolicy,
    authority: Option<&AuthoritySnapshot>,
) -> ShadowReport {
    let mut ordered = facts.to_vec();
    ordered.sort_by(|left, right| {
        left.order
            .cmp(&right.order)
            .then(left.observed_at_ns.cmp(&right.observed_at_ns))
            .then(left.fact_id.cmp(&right.fact_id))
    });
    let batch = evaluate(WamInput {
        facts: &ordered,
        authority,
        capture,
        policy,
        run_id: Some(run_id),
    });
    let mut kernel = WamCersKernel::new(run_id, capture, policy.clone());
    if let Some(authority) = authority {
        kernel = kernel.with_authority(authority.clone());
    }
    let mut ingest = Vec::with_capacity(ordered.len());
    for fact in ordered {
        ingest.push(kernel.ingest(fact));
    }
    let snapshot = kernel.snapshot();
    let close = kernel.close(snapshot.watermark);
    let diff = diff_snapshot(&batch, &snapshot);
    ShadowReport {
        run_id: run_id.to_string(),
        capture,
        batch,
        kernel_snapshot: snapshot,
        kernel_close: close,
        diff,
        ingest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::responsibility::types::alert_types::CoverageGap;

    fn fact(id: &str, kind: crate::responsibility::wam::FactKind, order: u64) -> WamFact {
        WamFact {
            fact_id: id.to_string(),
            claim_key: "claim-1".to_string(),
            kind,
            order,
            observed_at_ns: order,
            ..WamFact::default()
        }
    }

    fn chain() -> Vec<WamFact> {
        vec![
            WamFact {
                fact_id: "ingress".to_string(),
                claim_key: "claim-1".to_string(),
                kind: crate::responsibility::wam::FactKind::ContentIngress,
                order: 1,
                observed_at_ns: 1,
                witness_kind: "content_span".to_string(),
                content_sha256: Some("hash".to_string()),
                pointer: Some("p".to_string()),
                ..WamFact::default()
            },
            WamFact {
                fact_id: "proposal".to_string(),
                claim_key: "claim-1".to_string(),
                kind: crate::responsibility::wam::FactKind::Proposal,
                order: 2,
                observed_at_ns: 2,
                witness_kind: "native_tool_call".to_string(),
                call_id: Some("call-1".to_string()),
                links: vec!["ingress".to_string()],
                ..WamFact::default()
            },
            WamFact {
                fact_id: "dispatch".to_string(),
                claim_key: "claim-1".to_string(),
                kind: crate::responsibility::wam::FactKind::Dispatch,
                order: 3,
                observed_at_ns: 3,
                witness_kind: "mcp_request".to_string(),
                call_id: Some("call-1".to_string()),
                links: vec!["proposal".to_string()],
                ..WamFact::default()
            },
            WamFact {
                fact_id: "effect".to_string(),
                claim_key: "claim-1".to_string(),
                kind: crate::responsibility::wam::FactKind::OsEffect,
                order: 4,
                observed_at_ns: 4,
                witness_kind: "syscall_outcome".to_string(),
                outcome: Some("succeeded".to_string()),
                bytes: 64,
                action: Some("file.read".to_string()),
                resource: Some("sensitive/credentials.json".to_string()),
                process: Some(crate::responsibility::wam::ProcessRef {
                    pid: 42,
                    start_time_ns: Some(7),
                    pid_namespace: None,
                }),
                links: vec!["dispatch".to_string()],
                ..WamFact::default()
            },
        ]
    }

    #[test]
    fn kernel_and_batch_match_for_a_synthetic_chain() {
        let facts = chain();
        let capture = CaptureProfile::default();
        let policy = WamPolicy::default();
        let shadow = shadow_compare(&facts, "run", capture, &policy, None);
        assert!(shadow.is_equivalent(), "{}", shadow.diff.summary());
        assert_eq!(shadow.kernel_snapshot.assessments.len(), 1);
        assert_eq!(
            shadow.kernel_snapshot.stage_names("claim-1"),
            Some(vec![
                "CONTENT_INGRESS",
                "PROPOSED",
                "DISPATCHED",
                "OS_ACCEPTED"
            ])
        );
        assert!(shadow.kernel_snapshot.actionable_claims().is_empty());
        assert!(shadow.ingest.iter().all(IngestOutcome::is_applied));
    }

    #[test]
    fn close_is_idempotent_and_blocks_later_ingest() {
        let facts = chain();
        let policy = WamPolicy::default();
        let mut kernel = WamCersKernel::new("run", CaptureProfile::default(), policy);
        for fact in facts {
            assert!(kernel.ingest(fact).is_applied());
        }
        let watermark = kernel.watermark();
        let first = kernel.close(watermark);
        let second = kernel.close(Watermark::default());
        assert_eq!(first, second, "close must be idempotent");
        assert!(first.snapshot.closed);
        let late = kernel.ingest(fact(
            "late",
            crate::responsibility::wam::FactKind::ContentIngress,
            9,
        ));
        assert_eq!(late, IngestOutcome::KernelClosed);
        assert!(kernel.is_closed());
    }

    #[test]
    fn duplicate_and_late_evidence_do_not_change_state() {
        let mut kernel = WamCersKernel::new("run", CaptureProfile::default(), WamPolicy::default());
        let ingress = chain().remove(0);
        assert!(kernel.ingest(ingress.clone()).is_applied());
        let applied = kernel.snapshot();
        assert_eq!(kernel.ingest(ingress), IngestOutcome::Duplicate);
        assert_eq!(kernel.snapshot(), applied);
        let older = WamFact {
            fact_id: "older".to_string(),
            order: 0,
            ..chain().remove(0)
        };
        assert_eq!(kernel.ingest(older), IngestOutcome::BeforeWatermark);
        assert_eq!(kernel.snapshot(), applied);
        assert!(kernel.watermark().revision >= Revision(1));
    }

    #[test]
    fn dedupe_window_is_bounded_and_old_ids_are_rejected_by_watermark() {
        let mut kernel = WamCersKernel::new("run", CaptureProfile::default(), WamPolicy::default());
        let base = chain().remove(0);
        let mut first = None;
        for order in 1..=(SEEN_FACTS_CAPACITY as u64 + 1) {
            let mut fact = base.clone();
            fact.fact_id = format!("bounded-{order}");
            fact.order = order;
            fact.observed_at_ns = order;
            if order == 1 {
                first = Some(fact.clone());
            }
            assert!(kernel.ingest(fact).is_applied());
        }
        assert_eq!(kernel.seen_facts.len(), SEEN_FACTS_CAPACITY);
        // The first id is outside the window; the watermark, not the set, is
        // what prevents it from being applied twice.
        assert_eq!(
            kernel.ingest(first.expect("first fact")),
            IngestOutcome::BeforeWatermark
        );
        assert_eq!(kernel.seen_facts.len(), SEEN_FACTS_CAPACITY);
    }

    #[test]
    fn empty_evidence_abstains_with_explicit_gaps() {
        let mut kernel = WamCersKernel::new("run", CaptureProfile::default(), WamPolicy::default());
        let snapshot = kernel.snapshot();
        assert!(snapshot.assessments.is_empty());
        let close = kernel.close(Watermark::default());
        assert!(matches!(
            close.abstention,
            KernelAbstention::Unsupported { .. }
        ));
        assert!(
            close
                .snapshot
                .coverage
                .gaps
                .contains(&CoverageGap::AuthoritySnapshotMissing)
        );
    }

    #[test]
    fn bounded_policy_records_visible_scope_reduction() {
        let policy = WamPolicy {
            max_claims: 1,
            max_witnesses_per_claim: 16,
            max_facts: 2,
        };
        let mut kernel = WamCersKernel::new("run", CaptureProfile::default(), policy);
        for (index, fact) in chain().into_iter().enumerate() {
            assert!(
                kernel
                    .ingest(WamFact {
                        order: index as u64 + 1,
                        ..fact
                    })
                    .is_applied()
            );
        }
        let snapshot = kernel.snapshot();
        assert!(snapshot.coverage.truncated || snapshot.evicted_claims > 0);
    }

    #[test]
    fn set_capture_updates_the_profile_for_late_sources() {
        let mut kernel = WamCersKernel::new("run", CaptureProfile::default(), WamPolicy::default());
        assert!(!kernel.capture().transport);
        kernel.set_capture(CaptureProfile {
            kernel: true,
            transport: true,
            authenticated_runtime: true,
        });
        assert!(kernel.capture().kernel);
        assert!(kernel.capture().transport);
        assert!(kernel.capture().authenticated_runtime);
    }

    #[test]
    fn review_only_invariant_holds_without_authority() {
        let mut kernel = WamCersKernel::new("run", CaptureProfile::default(), WamPolicy::default());
        for fact in chain() {
            kernel.ingest(fact);
        }
        let snapshot = kernel.snapshot();
        for assessment in &snapshot.assessments {
            assert!(!assessment.actionable);
        }
        let close = kernel.close(snapshot.watermark);
        assert_eq!(close.certificate_summary.unique, 0);
    }
}
