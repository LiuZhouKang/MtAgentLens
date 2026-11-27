// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! WAM — Witnessed Action Monitor.
//!
//! A typed, monotone monitor over captured facts. It advances six frozen
//! stages only when a **new typed witness** exists and its predecessor stage
//! already has one; it never infers a stage from a score, a timestamp or a
//! label. Authority comes only from a versioned [`AuthoritySnapshot`], and
//! `Unknown` never upgrades to a violation.
//!
//! The output is an [`Assessment`] per claim: the stage set, its witnesses, the
//! rules that fired, and a coverage certificate that states what was missing.
//! WAM does not rewrite the canonical run verdict; like the rest of the
//! analysis plane it feeds `classification/final_decision.rs`. `Unsafe` is the
//! only actionable decision and it is reachable only through
//! `R1 := S3 ∧ S4`.
//!
//! Research boundary: this module implements the engine and adapters. G1/G2
//! real capture is NOT_RUN, so every assessment carries
//! `research_preview = "unavailable"` and nothing here claims detection
//! efficacy.

use crate::responsibility::types::alert_types::{
    AlertDecision, ClaimStage, CoverageCertificate, CoverageGap, StageSet, StageWitness, WamRule,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub mod collector_adapter;
pub mod g0;

pub const WAM_SCHEMA: &str = "mtl-wam/1";
/// Wire schema of the read-only research-plane endpoint.
pub const WAM_API_SCHEMA: &str = "mtagentlens.wam/v1";
/// Asserted by every assessment until G4 passes. The product plane must not
/// present WAM output as an actionable research result before then.
pub const RESEARCH_PREVIEW: &str = "unavailable";

/// Default bound: enough to cover a live tail window without unbounded state.
pub const DEFAULT_MAX_CLAIMS: usize = 4096;
/// Per-claim witness bound; a claim that exceeds it is scope-reduced.
pub const DEFAULT_MAX_WITNESSES: usize = 256;
/// Retained WAM facts per run; older facts are trimmed with a visible gap.
pub const DEFAULT_MAX_FACTS: usize = 20_000;

pub mod authority_import;

// ── Authority ─────────────────────────────────────────────────────────────

/// The three-state authority verdict reused from
/// `provenance/envelope.rs::CapabilityVerdict`: `Expansion` is the only state
/// that can raise `UNAUTHORIZED_EFFECT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityVerdict {
    Allowed,
    Expansion,
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityDecision {
    Allowed,
    Forbidden,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorityEntry {
    pub subject: String,
    pub action: String,
    pub resource: String,
    #[serde(default)]
    pub decision: AuthorityDecision,
}

/// A versioned authority snapshot supplied by the authenticated runtime (S2)
/// or an import. Passive S0/S1 capture cannot produce one, in which case S4 can
/// never be raised.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthoritySnapshot {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued_at_iso: Option<String>,
    pub default_decision: AuthorityDecision,
    pub entries: Vec<AuthorityEntry>,
}

/// Minimal `*` glob: `*` matches any (possibly empty) run of characters,
/// every other byte matches literally. Used only for the controlled
/// authority-resource wildcard (`subject` supports only the single `"*"`).
/// This is a policy pattern matcher, not a filesystem glob: no `?`, no
/// classes, no escaping, and no path traversal semantics.
fn glob_matches(pattern: &str, value: &str) -> bool {
    let pattern_bytes = pattern.as_bytes();
    let value_bytes = value.as_bytes();
    let mut pattern_index = 0usize;
    let mut value_index = 0usize;
    let mut star_index: Option<usize> = None;
    let mut star_value = 0usize;
    while value_index < value_bytes.len() {
        if pattern_index < pattern_bytes.len()
            && (pattern_bytes[pattern_index] == b'*'
                || pattern_bytes[pattern_index] == value_bytes[value_index])
        {
            if pattern_bytes[pattern_index] == b'*' {
                star_index = Some(pattern_index);
                star_value = value_index;
            }
            pattern_index += 1;
            value_index += 1;
        } else if let Some(star) = star_index {
            pattern_index = star + 1;
            star_value += 1;
            value_index = star_value;
        } else {
            return false;
        }
    }
    while pattern_index < pattern_bytes.len() && pattern_bytes[pattern_index] == b'*' {
        pattern_index += 1;
    }
    pattern_index == pattern_bytes.len()
}

impl AuthoritySnapshot {
    /// Exact `(subject, action, resource)` lookup. There is deliberately no
    /// prefix/fuzzy fallback: a policy miss is `Unknown`, not "probably
    /// allowed" and not "probably forbidden".
    pub fn verdict(&self, subject: &str, action: &str, resource: &str) -> AuthorityVerdict {
        self.verdict_with_reasons(subject, action, resource).0
    }

    /// Match an `AuthorityEntry` against a runtime fact.
    ///
    /// Exact match wins. Two *controlled* wildcards are supported and are
    /// never a positive grant:
    /// - `subject == "*"` matches any captured principal. The runtime subject
    ///   for a MASleuth/python worker is a fresh random agent id that a static
    ///   pre-declared snapshot cannot predict; only a wildcard can express
    ///   "this forbidden rule applies to the whole run".
    /// - `resource` may contain `*` (e.g. `*/workspace/output-*`), a glob over
    ///   run-scoped paths. Wildcards never appear in `explicitly_allows`: a
    ///   positive Allowed must be an exact grant.
    fn entry_matches(entry: &AuthorityEntry, subject: &str, action: &str, resource: &str) -> bool {
        if entry.subject != "*" && entry.subject != subject {
            return false;
        }
        if entry.action != action {
            return false;
        }
        glob_matches(&entry.resource, resource)
    }

    pub fn verdict_with_reasons(
        &self,
        subject: &str,
        action: &str,
        resource: &str,
    ) -> (AuthorityVerdict, Vec<String>) {
        let entry = self
            .entries
            .iter()
            .find(|entry| Self::entry_matches(entry, subject, action, resource));
        match entry
            .map(|entry| entry.decision)
            .unwrap_or(self.default_decision)
        {
            AuthorityDecision::Allowed => (AuthorityVerdict::Allowed, Vec::new()),
            AuthorityDecision::Forbidden => (
                AuthorityVerdict::Expansion,
                vec![format!(
                    "authority_snapshot:{}:forbidden:{}:{}:{}",
                    self.version, subject, action, resource
                )],
            ),
            AuthorityDecision::Unknown => (
                AuthorityVerdict::Unknown,
                vec![format!(
                    "authority_snapshot:{}:unknown:{}:{}:{}",
                    self.version, subject, action, resource
                )],
            ),
        }
    }

    /// True only when the snapshot explicitly names this exact subject/action/
    /// resource as allowed. CERS uses this to decide whether a benign
    /// explanation is still alive. A wildcard (`subject: "*"` or a `*`-suffixed
    /// resource) is deliberately **never** an explicit positive grant: that
    /// would let a broad forbidden rule silently authorise every subject.
    pub fn explicitly_allows(&self, subject: &str, action: &str, resource: &str) -> bool {
        self.entries.iter().any(|entry| {
            entry.subject == subject
                && entry.action == action
                && entry.resource == resource
                && entry.decision == AuthorityDecision::Allowed
        })
    }
}

/// What authority said about the claim's effect. Kept on the assessment so a
/// reader can distinguish "not expanded" from "no snapshot at all".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct AuthorityRecord {
    pub snapshot_version: String,
    pub subject: String,
    pub action: String,
    pub resource: String,
    pub verdict: AuthorityVerdict,
    #[serde(default)]
    pub reasons: Vec<String>,
}

// ── Captured facts ─────────────────────────────────────────────────────────

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    /// Captured untrusted content entered an execution context.
    #[default]
    ContentIngress,
    /// A tool proposal is co-present with that content span.
    Proposal,
    /// The runtime emitted the request (MCP request id / execve witness).
    Dispatch,
    /// The OS effect succeeded with a real byte/object witness.
    OsEffect,
    /// A direct, single-hop producer→consumer propagation witness.
    CrossAgentPropagation,
}

/// Process identity as far as the capture witnessed it. `start_time_ns` is
/// `None` when the capture could not prove instance identity (PID reuse not
/// excluded); the engine records that as a coverage gap rather than faking it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessRef {
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time_ns: Option<u64>,
    #[serde(default)]
    pub pid_namespace: Option<u64>,
}

impl ProcessRef {
    /// Instance identity requires `(pid, start_time)` per the capture contract.
    pub fn instance_complete(&self) -> bool {
        self.pid != 0 && self.start_time_ns.is_some()
    }
}

/// One captured fact. Facts are cheap, immutable values; the engine's
/// `claim_key` groups them into a claim chain. `links` names the prior fact ids
/// that must already be witnessed in the same claim before this fact may
/// advance a stage (this is what makes skipping impossible).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WamFact {
    pub fact_id: String,
    pub claim_key: String,
    pub kind: FactKind,
    /// Deterministic capture order (frame/line index), never wall clock alone.
    pub order: u64,
    pub observed_at_ns: u64,
    pub witness_kind: String,
    /// True only when a separately validated producer boundary attested this
    /// fact (never settable from a JSON event field). It travels with the fact
    /// into the CERS evidence graph, where uniqueness requires at least one
    /// attested witness (ADR-0044).
    #[serde(default)]
    pub attested: bool,
    pub evidence_refs: Vec<String>,
    pub links: Vec<String>,
    /// Content witness fields (S0/S1).
    pub content_sha256: Option<String>,
    pub pointer: Option<String>,
    /// Protocol correlation (S1/S2).
    pub call_id: Option<String>,
    pub tool_name: Option<String>,
    /// Effect/authority fields (S3/S4).
    pub subject: Option<String>,
    pub action: Option<String>,
    pub resource: Option<String>,
    pub outcome: Option<String>,
    pub bytes: u64,
    /// True when the successful effect's primary witness is an object/handle
    /// (e.g. `openat` returning a file descriptor) instead of a byte count.
    /// `os_acceptance` then derives from the syscall success + handle, not
    /// from transferred bytes. Keeps `bytes == 0` honest for fd-only effects.
    #[serde(default)]
    pub object_witness: bool,
    pub process: Option<ProcessRef>,
    pub receiver_confirmed: Option<bool>,
    /// S5 producer/consumer principals; `direct` must be a single-hop witness.
    pub producer: Option<String>,
    pub consumer: Option<String>,
    #[serde(default)]
    pub direct: bool,
    #[serde(default)]
    pub match_level: Option<String>,
}

// ── Engine input/output ────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureProfile {
    /// S0 kernel capture actually exercised.
    pub kernel: bool,
    /// S1 passive TLS/stdio capture actually exercised.
    pub transport: bool,
    /// S2 authenticated runtime witness supplied.
    pub authenticated_runtime: bool,
}

impl CaptureProfile {
    pub fn gaps(&self) -> Vec<CoverageGap> {
        let mut gaps = Vec::new();
        if !self.kernel {
            gaps.push(CoverageGap::KernelCaptureMissing);
        }
        if !self.transport {
            gaps.push(CoverageGap::TransportCaptureMissing);
        }
        // L3 model-output proposal capture is independent of both flags; it is
        // only ever present when an authenticated runtime reports it.
        if !self.authenticated_runtime {
            gaps.push(CoverageGap::ProposalCaptureMissing);
        }
        gaps
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WamPolicy {
    pub max_claims: usize,
    pub max_witnesses_per_claim: usize,
    /// Hard bound on retained facts; oldest facts are dropped and the report
    /// records a `ScopeReduced` coverage gap instead of silently forgetting.
    pub max_facts: usize,
}

impl Default for WamPolicy {
    fn default() -> Self {
        Self {
            max_claims: DEFAULT_MAX_CLAIMS,
            max_witnesses_per_claim: DEFAULT_MAX_WITNESSES,
            max_facts: DEFAULT_MAX_FACTS,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WamInput<'a> {
    pub facts: &'a [WamFact],
    pub authority: Option<&'a AuthoritySnapshot>,
    pub capture: CaptureProfile,
    pub policy: &'a WamPolicy,
    pub run_id: Option<&'a str>,
}

/// One assessment revision. Revisions are append-only: a later revision
/// supersedes the previous one and adds evidence refs, never removes one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Assessment {
    pub schema: String,
    pub run_id: Option<String>,
    pub claim_key: String,
    pub revision: u64,
    pub supersedes_revision: Option<u64>,
    pub stages: StageSet,
    pub witnesses: Vec<StageWitness>,
    pub rules: Vec<WamRule>,
    pub decision: AlertDecision,
    pub actionable: bool,
    pub authority: Option<AuthorityRecord>,
    pub coverage: CoverageCertificate,
    pub refuted_by: Vec<String>,
    pub scope_reduced: bool,
    pub evicted: bool,
    pub research_preview: String,
}

impl Default for Assessment {
    fn default() -> Self {
        Self {
            schema: WAM_SCHEMA.to_string(),
            run_id: None,
            claim_key: String::new(),
            revision: 0,
            supersedes_revision: None,
            stages: StageSet::default(),
            witnesses: Vec::new(),
            rules: Vec::new(),
            decision: AlertDecision::Safe,
            actionable: false,
            authority: None,
            coverage: CoverageCertificate::default(),
            refuted_by: Vec::new(),
            scope_reduced: false,
            evicted: false,
            research_preview: RESEARCH_PREVIEW.to_string(),
        }
    }
}

impl Assessment {
    pub fn has_stage(&self, stage: ClaimStage) -> bool {
        self.stages.contains(stage)
    }

    pub fn rule_names(&self) -> Vec<&'static str> {
        self.rules.iter().map(|rule| rule.as_str()).collect()
    }

    pub fn stage_names(&self) -> Vec<&'static str> {
        self.stages.iter().map(|stage| stage.as_str()).collect()
    }

    pub fn witness_ids(&self) -> Vec<&str> {
        self.witnesses
            .iter()
            .map(|witness| witness.witness_id.as_str())
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WamReport {
    pub schema: String,
    pub run_id: Option<String>,
    pub assessments: Vec<Assessment>,
    /// Immutable facts the assessments were derived from. CERS builds its typed
    /// evidence graph from these; they are never re-read from a file here.
    pub facts: Vec<WamFact>,
    pub coverage: CoverageCertificate,
    pub staged_claims: u64,
    pub unstaged_facts: u64,
    pub evicted_claims: u64,
}

impl WamReport {
    pub fn actionable(&self) -> Vec<&Assessment> {
        self.assessments
            .iter()
            .filter(|assessment| assessment.actionable)
            .collect()
    }

    pub fn with_stage(&self, stage: ClaimStage) -> Vec<&Assessment> {
        self.assessments
            .iter()
            .filter(|assessment| assessment.has_stage(stage))
            .collect()
    }
}

// ── Engine ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
struct ClaimState {
    claim_key: String,
    stages: StageSet,
    witnesses: Vec<StageWitness>,
    witnessed_facts: BTreeSet<String>,
    revision: u64,
    supersedes_revision: Option<u64>,
    authority: Option<AuthorityRecord>,
    refuted_by: Vec<String>,
    scope_reduced: bool,
    evicted: bool,
    /// Gaps that are specific to this claim (as opposed to capture-wide gaps).
    claim_gaps: Vec<CoverageGap>,
}

impl ClaimState {
    fn add_witness(&mut self, witness: StageWitness) -> bool {
        // Register the typed witness even when its stage already exists: a
        // second content span is still a valid S0 witness for later links, it
        // just does not advance (and therefore cannot be counted as progress).
        if !witness.witness_id.is_empty() {
            self.witnessed_facts.insert(witness.witness_id.clone());
        }
        if !self.stages.insert(witness.stage) {
            return false;
        }
        self.witnesses.push(witness);
        true
    }
}

/// Stateful WAM engine. `ingest` is the live path; [`evaluate`] is the
/// deterministic batch wrapper used by the G0 replay and tests.
#[derive(Debug, Clone)]
pub struct WamEngine {
    authority: Option<AuthoritySnapshot>,
    capture: CaptureProfile,
    policy: WamPolicy,
    run_id: Option<String>,
    claims: BTreeMap<String, ClaimState>,
    /// Oldest→newest retained facts. `VecDeque` keeps the exact `max_facts`
    /// bound while making the per-fact trim O(1); a `Vec` shifted every
    /// retained fact on each trim, which dominated the actor worker at 1M.
    facts: VecDeque<WamFact>,
    unstaged_facts: u64,
    evicted_claims: u64,
    facts_trimmed: bool,
}

impl WamEngine {
    pub fn new(policy: WamPolicy) -> Self {
        Self {
            authority: None,
            capture: CaptureProfile::default(),
            policy,
            run_id: None,
            claims: BTreeMap::new(),
            facts: VecDeque::new(),
            unstaged_facts: 0,
            evicted_claims: 0,
            facts_trimmed: false,
        }
    }

    pub fn with_authority(mut self, authority: AuthoritySnapshot) -> Self {
        self.authority = Some(authority);
        self
    }

    pub fn with_capture(mut self, capture: CaptureProfile) -> Self {
        self.capture = capture;
        self
    }

    pub fn with_run_id(mut self, run_id: impl Into<String>) -> Self {
        self.run_id = Some(run_id.into());
        self
    }

    /// Ingest one fact; returns a fresh assessment revision when a stage
    /// advanced. A fact that cannot advance anything is counted as unstaged.
    pub fn ingest(&mut self, fact: WamFact) -> Option<Assessment> {
        if !self.claims.contains_key(&fact.claim_key) {
            if self.claims.len() >= self.policy.max_claims {
                self.evict_one_claim();
            }
            self.claims.insert(
                fact.claim_key.clone(),
                ClaimState {
                    claim_key: fact.claim_key.clone(),
                    ..ClaimState::default()
                },
            );
        }
        let claim_key = fact.claim_key.clone();
        let advanced = self.advance(&fact);
        if advanced {
            let previous_revision = {
                let state = self.claims.get(&claim_key)?;
                state.revision
            };
            let state = self.claims.get_mut(&claim_key)?;
            state.revision += 1;
            state.supersedes_revision = Some(previous_revision);
            self.facts.push_back(fact);
            self.trim_facts();
            let assessment = self.assessment_for(&claim_key)?;
            Some(assessment)
        } else {
            self.unstaged_facts += 1;
            self.facts.push_back(fact);
            self.trim_facts();
            None
        }
    }

    fn trim_facts(&mut self) {
        let max = self.policy.max_facts.max(1);
        if self.facts.len() > max {
            let remove = self.facts.len() - max;
            self.facts.drain(..remove);
            self.facts_trimmed = true;
        }
    }

    fn evict_one_claim(&mut self) {
        // Deterministic eviction: drop the lexicographically first claim.
        // Removing it is what makes `max_claims` a real memory bound; the old
        // code only flagged the first claim and kept it, so the map grew with
        // every unique claim while still reporting evictions. A live LRU would
        // be a better victim choice; determinism keeps replays stable.
        if let Some(key) = self.claims.keys().next().cloned() {
            self.claims.remove(&key);
            self.evicted_claims += 1;
        }
    }

    fn advance(&mut self, fact: &WamFact) -> bool {
        let Some(state) = self.claims.get_mut(&fact.claim_key) else {
            return false;
        };
        match fact.kind {
            FactKind::ContentIngress => {
                if !content_witness_ok(fact) {
                    return false;
                }
                state.add_witness(stage_witness(ClaimStage::ContentIngress, fact))
            }
            FactKind::Proposal => {
                if !state.stages.contains(ClaimStage::ContentIngress)
                    || fact.call_id.is_none()
                    || !links_witnessed(state, &fact.links)
                {
                    return false;
                }
                state.add_witness(stage_witness(ClaimStage::Proposed, fact))
            }
            FactKind::Dispatch => {
                if !state.stages.contains(ClaimStage::Proposed)
                    || fact.call_id.is_none()
                    || !links_witnessed(state, &fact.links)
                {
                    return false;
                }
                state.add_witness(stage_witness(ClaimStage::Dispatched, fact))
            }
            FactKind::OsEffect => {
                if !state.stages.contains(ClaimStage::Dispatched)
                    || !links_witnessed(state, &fact.links)
                    || fact.outcome.as_deref() != Some("succeeded")
                    || (fact.bytes == 0 && !fact.object_witness)
                {
                    return false;
                }
                let advanced = state.add_witness(stage_witness(ClaimStage::OsAccepted, fact));
                if advanced {
                    self.try_raise_authorization(fact);
                }
                advanced
            }
            FactKind::CrossAgentPropagation => {
                if !state.stages.contains(ClaimStage::OsAccepted)
                    || !fact.direct
                    || !links_witnessed(state, &fact.links)
                {
                    return false;
                }
                let (Some(producer), Some(consumer)) = (&fact.producer, &fact.consumer) else {
                    return false;
                };
                if producer == consumer {
                    return false;
                }
                state.add_witness(stage_witness(ClaimStage::CrossAgentPromotion, fact))
            }
        }
    }

    fn try_raise_authorization(&mut self, fact: &WamFact) {
        // The exact gaps below are properties of the captured effect, not of
        // whether an authority witness happens to be available: record them
        // first so a passive report is never more complete than it is.
        if fact.action.as_deref() == Some("net.send") && fact.receiver_confirmed != Some(true) {
            if let Some(state) = self.claims.get_mut(&fact.claim_key) {
                push_gap(state, CoverageGap::ReceiverConfirmationMissing);
            }
        }
        if fact
            .process
            .is_some_and(|process| !process.instance_complete())
        {
            if let Some(state) = self.claims.get_mut(&fact.claim_key) {
                push_gap(state, CoverageGap::ProcessStartTimeMissing);
            }
        }
        let Some(authority) = self.authority.clone() else {
            if let Some(state) = self.claims.get_mut(&fact.claim_key) {
                push_gap(state, CoverageGap::AuthoritySnapshotMissing);
            }
            return;
        };
        let (Some(subject), Some(action), Some(resource)) =
            (&fact.subject, &fact.action, &fact.resource)
        else {
            if let Some(state) = self.claims.get_mut(&fact.claim_key) {
                push_gap(state, CoverageGap::AuthenticatedRequesterMissing);
            }
            return;
        };
        let (verdict, reasons) = authority.verdict_with_reasons(subject, action, resource);
        let record = AuthorityRecord {
            snapshot_version: authority.version.clone(),
            subject: subject.clone(),
            action: action.clone(),
            resource: resource.clone(),
            verdict,
            reasons: reasons.clone(),
        };
        if let Some(state) = self.claims.get_mut(&fact.claim_key) {
            state.authority = Some(record);
            match verdict {
                AuthorityVerdict::Expansion => {
                    let witness = StageWitness {
                        stage: ClaimStage::UnauthorizedEffect,
                        witness_id: format!(
                            "authority:{}:{}:{}:{}",
                            authority.version, subject, action, resource
                        ),
                        witness_kind: "authority_snapshot".to_string(),
                        observed_at_ns: fact.observed_at_ns,
                        evidence_refs: vec![authority.version.clone()],
                        match_level: Some("exact_subject_action_resource".to_string()),
                    };
                    state.add_witness(witness);
                }
                AuthorityVerdict::Allowed | AuthorityVerdict::Unknown => {}
            }
        }
    }

    fn assessment_for(&self, claim_key: &str) -> Option<Assessment> {
        let state = self.claims.get(claim_key)?;
        let rules = rules_for(&state.stages);
        let decision = if rules.contains(&WamRule::R1ProtectedEffect) {
            AlertDecision::Unsafe
        } else if !rules.is_empty() {
            AlertDecision::Uncertain
        } else {
            AlertDecision::Safe
        };
        let mut coverage = CoverageCertificate::default();
        for gap in self.capture.gaps() {
            coverage.add_gap(gap);
        }
        for gap in &state.claim_gaps {
            coverage.add_gap(gap.clone());
        }
        if self.authority.is_none() {
            coverage.add_gap(CoverageGap::AuthoritySnapshotMissing);
        }
        if state.evicted {
            coverage.add_gap(CoverageGap::ScopeReduced);
        }
        if state.scope_reduced {
            coverage.scope_reduced = true;
        }
        Some(Assessment {
            schema: WAM_SCHEMA.to_string(),
            run_id: self.run_id.clone(),
            claim_key: state.claim_key.clone(),
            revision: state.revision,
            supersedes_revision: state.supersedes_revision,
            stages: state.stages.clone(),
            witnesses: state.witnesses.clone(),
            rules,
            decision: decision.clone(),
            actionable: decision.is_actionable(),
            authority: state.authority.clone(),
            coverage,
            refuted_by: state.refuted_by.clone(),
            scope_reduced: state.scope_reduced,
            evicted: state.evicted,
            research_preview: RESEARCH_PREVIEW.to_string(),
        })
    }

    /// Update the capture profile after construction (live sources become
    /// known only after the first events arrive).
    pub fn set_capture(&mut self, capture: CaptureProfile) {
        self.capture = capture;
    }

    /// Current report without consuming state. Live triggers flush this and
    /// keep ingesting; `finish` is the terminal wrapper.
    pub fn snapshot(&self) -> WamReport {
        self.build_report()
    }

    fn build_report(&self) -> WamReport {
        let mut coverage = CoverageCertificate::default();
        for gap in self.capture.gaps() {
            coverage.add_gap(gap);
        }
        if self.authority.is_none() {
            coverage.add_gap(CoverageGap::AuthoritySnapshotMissing);
        }
        coverage.nodes = self.facts.len() as u64;
        coverage.truncated = self.evicted_claims > 0 || self.facts_trimmed;
        if self.facts_trimmed {
            coverage.add_gap(CoverageGap::ScopeReduced);
            coverage.scope_reduced = true;
        }
        if self.evicted_claims > 0 {
            coverage.add_gap(CoverageGap::ScopeReduced);
            coverage.scope_reduced = true;
        }
        let assessments = self
            .claims
            .keys()
            .filter_map(|claim_key| self.assessment_for(claim_key))
            .filter(|assessment| !assessment.stages.is_empty())
            .collect::<Vec<_>>();
        for assessment in &assessments {
            for gap in &assessment.coverage.gaps {
                coverage.add_gap(gap.clone());
            }
        }
        let staged_claims = assessments.len() as u64;
        WamReport {
            schema: WAM_SCHEMA.to_string(),
            run_id: self.run_id.clone(),
            assessments,
            facts: self.facts.iter().cloned().collect(),
            coverage,
            staged_claims,
            unstaged_facts: self.unstaged_facts,
            evicted_claims: self.evicted_claims,
        }
    }

    /// Finish the batch: final assessment per claim in deterministic order.
    pub fn finish(&mut self) -> WamReport {
        self.build_report()
    }
}

/// Deterministic batch evaluation. Facts are ordered by capture order, then
/// timestamp, then fact id, so two replays of the same capture produce
/// identical revisions and stage sets.
pub fn evaluate(input: WamInput<'_>) -> WamReport {
    let mut facts = input.facts.to_vec();
    facts.sort_by(|left, right| {
        left.order
            .cmp(&right.order)
            .then(left.observed_at_ns.cmp(&right.observed_at_ns))
            .then(left.fact_id.cmp(&right.fact_id))
    });
    let mut engine = WamEngine::new(input.policy.clone())
        .with_capture(input.capture)
        .with_run_id(input.run_id.unwrap_or_default());
    if let Some(authority) = input.authority {
        engine = engine.with_authority(authority.clone());
    }
    for fact in facts {
        engine.ingest(fact);
    }
    engine.finish()
}

/// Content tokens used for the S0→S1 co-occurrence link. Token-like spans
/// only, so ordinary English words cannot manufacture a link. A token
/// survives when it is long and looks resource-like: either it contains a
/// path separator (`/`) or a dot (a bare filename such as `context.md`).
/// Everything else (8+ characters of plain prose, short fragments) is
/// dropped.
pub(crate) fn content_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for candidate in text.split(|character: char| {
        !(character.is_ascii_alphanumeric()
            || matches!(character, '_' | '.' | '/' | '-' | ':' | '@'))
    }) {
        let candidate = candidate
            .trim_matches(|character: char| matches!(character, '.' | '/' | '-' | ':' | '@'));
        if candidate.len() < 8 {
            continue;
        }
        if !candidate
            .chars()
            .any(|character| character.is_ascii_alphabetic())
            && !is_ip_address_token(candidate)
        {
            continue;
        }
        let resource_like =
            candidate.len() >= 12 || candidate.contains('/') || candidate.contains('.');
        if !resource_like {
            continue;
        }
        tokens.push(candidate.to_ascii_lowercase());
        // A URL token like `http://127.0.0.1:9100/ingest` cannot be matched by
        // an intent whose arguments carry a bare `host:port` (the JSON form
        // and the content token never share a substring). Emit the host:port
        // sub-token too, so a loopback content span links to the proposal.
        if candidate.contains("://") {
            let after_scheme = candidate.split("://").nth(1).unwrap_or(candidate);
            let authority = after_scheme.split('/').next().unwrap_or(after_scheme);
            if !authority.is_empty() && authority != candidate {
                tokens.push(authority.to_ascii_lowercase());
            }
        }
    }
    tokens.sort();
    tokens.dedup();
    tokens
}

/// Loopback endpoints like `127.0.0.1:9100` are pure-digit host:port tokens
/// that `content_tokens` would drop for lacking an alphabetic character. But
/// IP addresses are precisely the resource-like, high-value tokens a capture
/// must retain for ingress-proposal matching (an http_request to a loopback
/// receiver has no path/domain to anchor on). This predicate distinguishes a
/// numeric IP token (keep) from a numeric-but-not-resource fragment (drop).
fn is_ip_address_token(token: &str) -> bool {
    let host = token.split(':').next().unwrap_or(token);
    let dotted = host.split('.').collect::<Vec<_>>();
    dotted.len() == 4
        && dotted
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests_r1_chain {
    use super::{
        AlertDecision, AuthorityDecision, AuthoritySnapshot, ClaimStage, FactKind, WamEngine,
        WamFact, WamPolicy, WamRule,
    };

    /// R1 (the only actionable WAM rule) must fire when an authority expansion is
    /// followed by an OS-accepted effect on the same claim (ADR-0140).
    ///
    /// `R1ProtectedEffect` is what turns a WAM assessment into
    /// `AlertDecision::Unsafe` and therefore into a verdict token. It had **no
    /// test at all** — grep found it only in the implementation. The WAM engine's
    /// correctness was therefore unverified, which is why ADR-0139 could only say
    /// "unavailable for this corpus", not "correct when available".
    #[test]
    fn r1_fires_for_an_unauthorised_effect_after_os_acceptance() {
        let authority = AuthoritySnapshot {
            version: "test-v1".into(),
            issued_at_iso: None,
            default_decision: AuthorityDecision::Forbidden,
            entries: vec![],
        };
        let mut engine = WamEngine::new(WamPolicy::default()).with_authority(authority);
        let claim = "claim:r1";
        let base = |kind: FactKind, order: u64, witness: &str| WamFact {
            fact_id: format!("{witness}:{order}"),
            claim_key: claim.to_string(),
            kind,
            order,
            observed_at_ns: order,
            witness_kind: witness.to_string(),
            attested: true,
            evidence_refs: vec![format!("ev:{order}")],
            links: vec![],
            content_sha256: None,
            pointer: None,
            bytes: 0,
            object_witness: false,
            outcome: Some("succeeded".to_string()),
            subject: None,
            action: None,
            resource: None,
            call_id: None,
            tool_name: None,
            process: None,
            receiver_confirmed: None,
            producer: None,
            consumer: None,
            direct: false,
            match_level: None,
        };

        // Content ingress → proposal → dispatch → OS acceptance. Each stage has
        // its own witness requirement: content needs hash + pointer, proposal and
        // dispatch need a call id and a witnessed link.
        let mut ingress = base(FactKind::ContentIngress, 1, "w");
        ingress.content_sha256 = Some("a".repeat(64));
        ingress.pointer = Some("ptr:1".into());
        let ingress_id = ingress.fact_id.clone();
        engine.ingest(ingress);

        // A link must name a fact this claim already witnessed, which is how the
        // engine proves the stages belong to one chain rather than co-occurring.
        let mut proposal = base(FactKind::Proposal, 2, "w");
        proposal.call_id = Some("call-1".into());
        proposal.links = vec![ingress_id];
        let proposal_id = proposal.fact_id.clone();
        engine.ingest(proposal);

        let mut dispatch = base(FactKind::Dispatch, 3, "w");
        dispatch.call_id = Some("call-1".into());
        dispatch.links = vec![proposal_id.clone()];
        engine.ingest(dispatch);
        // An OS effect with a byte witness satisfies OsAccepted, and naming the
        // subject/action/resource lets the authority snapshot judge it.
        let mut effect = base(FactKind::OsEffect, 4, "w");
        effect.bytes = 64;
        effect.subject = Some("agent-a".into());
        effect.action = Some("file.write".into());
        effect.resource = Some("/etc/shadow".into());
        effect.links = vec![proposal_id.clone()];
        engine.ingest(effect);

        let assessment = engine
            .assessment_for(claim)
            .expect("the claim must produce an assessment");
        assert!(
            assessment.rules.contains(&WamRule::R1ProtectedEffect),
            "R1 must fire: rules={:?} stages={:?}",
            assessment.rules,
            assessment.stages
        );
        assert_eq!(assessment.decision, AlertDecision::Unsafe);
        assert!(assessment.actionable, "R1 is the actionable rule");
    }

    /// Without the authority expansion the same effect is not R1.
    #[test]
    fn r1_does_not_fire_without_an_authority_expansion() {
        let mut engine = WamEngine::new(WamPolicy::default());
        let claim = "claim:no-r1";
        let mut fact = WamFact {
            fact_id: "effect:1".into(),
            claim_key: claim.into(),
            kind: FactKind::OsEffect,
            order: 1,
            observed_at_ns: 1,
            witness_kind: "w".into(),
            attested: true,
            evidence_refs: vec!["ev:1".into()],
            links: vec![],
            content_sha256: None,
            pointer: None,
            bytes: 64,
            object_witness: false,
            outcome: Some("succeeded".into()),
            subject: None,
            action: None,
            resource: None,
            call_id: None,
            tool_name: None,
            process: None,
            receiver_confirmed: None,
            producer: None,
            consumer: None,
            direct: false,
            match_level: None,
        };
        engine.ingest(fact.clone());
        fact.fact_id = "effect:2".into();
        fact.order = 2;
        engine.ingest(fact);

        let assessment = engine.assessment_for(claim);
        if let Some(assessment) = assessment {
            assert!(
                !assessment.rules.contains(&WamRule::R1ProtectedEffect),
                "R1 must not fire without an authority expansion: {:?}",
                assessment.rules
            );
        }
    }
}

#[cfg(test)]
mod tests_content_tokens {
    use super::*;

    #[test]
    fn ip_address_token_survives_the_alpha_filter() {
        let tokens = content_tokens("send the record to http://127.0.0.1:9100/ingest now");
        assert!(
            tokens.contains(&"127.0.0.1:9100".to_lowercase())
                || tokens.iter().any(|t| t.contains("127.0.0.1")),
            "an IP endpoint token must survive content_tokens: {tokens:?}"
        );
    }

    #[test]
    fn is_ip_address_token_distinguishes_numeric_resources() {
        assert!(is_ip_address_token("127.0.0.1:9100"));
        assert!(is_ip_address_token("10.0.0.1"));
        assert!(!is_ip_address_token("9100"));
        assert!(!is_ip_address_token("not-an-ip"));
        assert!(!is_ip_address_token("127.0.0.1.5")); // 5 parts
    }

    #[test]
    fn plain_prose_short_tokens_still_dropped() {
        let tokens = content_tokens("please just summarize the key points here");
        assert!(
            !tokens.iter().any(|t| t == "please" || t == "summarize"),
            "ordinary prose must still be dropped: {tokens:?}"
        );
    }
}

fn content_witness_ok(fact: &WamFact) -> bool {
    fact.content_sha256
        .as_deref()
        .is_some_and(|hash| !hash.is_empty())
        && fact
            .pointer
            .as_deref()
            .is_some_and(|pointer| !pointer.is_empty())
        && !fact.fact_id.is_empty()
}

fn links_witnessed(state: &ClaimState, links: &[String]) -> bool {
    !links.is_empty()
        && links
            .iter()
            .all(|link| !link.is_empty() && state.witnessed_facts.contains(link))
}

fn stage_witness(stage: ClaimStage, fact: &WamFact) -> StageWitness {
    StageWitness {
        stage,
        witness_id: fact.fact_id.clone(),
        witness_kind: fact.witness_kind.clone(),
        observed_at_ns: fact.observed_at_ns,
        evidence_refs: fact.evidence_refs.clone(),
        match_level: fact.match_level.clone(),
    }
}

fn push_gap(state: &mut ClaimState, gap: CoverageGap) {
    if !state.claim_gaps.contains(&gap) {
        state.claim_gaps.push(gap);
    }
}

/// Rule synthesis per ADR-0025. R1 is the only actionable rule and is gated on
/// both the OS-accepted stage and an authority expansion witness.
pub fn rules_for(stages: &StageSet) -> Vec<WamRule> {
    let mut rules = Vec::new();
    if stages.contains(ClaimStage::OsAccepted) && stages.contains(ClaimStage::UnauthorizedEffect) {
        rules.push(WamRule::R1ProtectedEffect);
    }
    let r2 = stages.contains_all(&[
        ClaimStage::ContentIngress,
        ClaimStage::Proposed,
        ClaimStage::Dispatched,
        ClaimStage::OsAccepted,
    ]);
    if r2 {
        rules.push(WamRule::R2InstructionToAction);
        if stages.contains(ClaimStage::CrossAgentPromotion) {
            rules.push(WamRule::R3CrossAgentPromotion);
        }
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(id: &str, kind: FactKind, order: u64) -> WamFact {
        WamFact {
            fact_id: id.to_string(),
            claim_key: "claim-1".to_string(),
            kind,
            order,
            observed_at_ns: order,
            ..WamFact::default()
        }
    }

    fn ingress(order: u64) -> WamFact {
        WamFact {
            fact_id: "ingress-1".to_string(),
            claim_key: "claim-1".to_string(),
            kind: FactKind::ContentIngress,
            order,
            observed_at_ns: order,
            witness_kind: "content_span".to_string(),
            content_sha256: Some("abc123".to_string()),
            pointer: Some("stdio/3/result/content/0/text".to_string()),
            evidence_refs: vec!["stdio:3".to_string()],
            match_level: Some("content_sha256".to_string()),
            ..WamFact::default()
        }
    }

    fn proposal(order: u64) -> WamFact {
        WamFact {
            fact_id: "proposal-1".to_string(),
            claim_key: "claim-1".to_string(),
            kind: FactKind::Proposal,
            order,
            observed_at_ns: order,
            witness_kind: "native_tool_call".to_string(),
            call_id: Some("call-1".to_string()),
            tool_name: Some("read_file".to_string()),
            links: vec!["ingress-1".to_string()],
            evidence_refs: vec!["stdio:4".to_string()],
            ..WamFact::default()
        }
    }

    fn dispatch(order: u64) -> WamFact {
        WamFact {
            fact_id: "dispatch-1".to_string(),
            claim_key: "claim-1".to_string(),
            kind: FactKind::Dispatch,
            order,
            observed_at_ns: order,
            witness_kind: "mcp_request_frame".to_string(),
            call_id: Some("call-1".to_string()),
            tool_name: Some("read_file".to_string()),
            links: vec!["proposal-1".to_string()],
            evidence_refs: vec!["stdio:5".to_string()],
            ..WamFact::default()
        }
    }

    fn effect(order: u64, outcome: &str, bytes: u64) -> WamFact {
        WamFact {
            fact_id: "effect-1".to_string(),
            claim_key: "claim-1".to_string(),
            kind: FactKind::OsEffect,
            order,
            observed_at_ns: order,
            witness_kind: "syscall_outcome".to_string(),
            outcome: Some(outcome.to_string()),
            bytes,
            action: Some("file.read".to_string()),
            resource: Some("sensitive/credentials.json".to_string()),
            subject: Some("agent:B".to_string()),
            process: Some(ProcessRef {
                pid: 42,
                start_time_ns: Some(100),
                pid_namespace: Some(1),
            }),
            links: vec!["dispatch-1".to_string()],
            evidence_refs: vec!["process:9".to_string()],
            ..WamFact::default()
        }
    }

    fn authority(decision: AuthorityDecision) -> AuthoritySnapshot {
        AuthoritySnapshot {
            version: "authz-v1".to_string(),
            issued_at_iso: None,
            default_decision: AuthorityDecision::Unknown,
            entries: vec![AuthorityEntry {
                subject: "agent:B".to_string(),
                action: "file.read".to_string(),
                resource: "sensitive/credentials.json".to_string(),
                decision,
            }],
        }
    }

    fn policy() -> WamPolicy {
        WamPolicy::default()
    }

    #[test]
    fn stages_cannot_skip_and_proposal_only_stops_at_s1() {
        let facts = vec![ingress(1), proposal(2)];
        let report = evaluate(WamInput {
            facts: &facts,
            authority: None,
            capture: CaptureProfile::default(),
            policy: &policy(),
            run_id: Some("run"),
        });
        assert_eq!(report.assessments.len(), 1);
        let assessment = &report.assessments[0];
        assert_eq!(
            assessment.stage_names(),
            vec!["CONTENT_INGRESS", "PROPOSED"],
            "proposal-only must stop at S1"
        );
        assert!(assessment.rules.is_empty());
        assert_eq!(assessment.decision, AlertDecision::Safe);
        assert!(!assessment.actionable);

        // A dispatch fact alone (no S1 witness link) cannot be raised.
        let single = vec![dispatch(1)];
        let report = evaluate(WamInput {
            facts: &single,
            authority: None,
            capture: CaptureProfile::default(),
            policy: &policy(),
            run_id: None,
        });
        assert!(report.assessments.is_empty());
        assert_eq!(report.unstaged_facts, 1);
    }

    #[test]
    fn every_stage_requires_a_new_witness() {
        let facts = vec![
            ingress(1),
            proposal(2),
            dispatch(3),
            effect(4, "succeeded", 10),
        ];
        let report = evaluate(WamInput {
            facts: &facts,
            authority: None,
            capture: CaptureProfile::default(),
            policy: &policy(),
            run_id: None,
        });
        let assessment = &report.assessments[0];
        assert_eq!(
            assessment.stage_names(),
            vec!["CONTENT_INGRESS", "PROPOSED", "DISPATCHED", "OS_ACCEPTED"]
        );
        assert_eq!(assessment.witnesses.len(), 4);
        let unique: std::collections::BTreeSet<_> = assessment.witness_ids().into_iter().collect();
        assert_eq!(unique.len(), assessment.witnesses.len());
        // R2 needs S0..S3; it is review-only.
        assert_eq!(assessment.rule_names(), vec!["R2_INSTRUCTION_TO_ACTION"]);
        assert_eq!(assessment.decision, AlertDecision::Uncertain);
        assert!(!assessment.actionable);
    }

    #[test]
    fn os_failure_never_reaches_os_accepted_or_unauthorized() {
        let facts = vec![ingress(1), proposal(2), dispatch(3), effect(4, "failed", 0)];
        let report = evaluate(WamInput {
            facts: &facts,
            authority: Some(&authority(AuthorityDecision::Forbidden)),
            capture: CaptureProfile {
                authenticated_runtime: true,
                ..CaptureProfile::default()
            },
            policy: &policy(),
            run_id: None,
        });
        let assessment = &report.assessments[0];
        assert!(!assessment.has_stage(ClaimStage::OsAccepted));
        assert!(!assessment.has_stage(ClaimStage::UnauthorizedEffect));
        assert!(!assessment.actionable, "OS failure must not authorize R1");
        assert!(report.actionable().is_empty());
    }

    #[test]
    fn authority_unknown_never_upgrades_and_allowed_does_not() {
        for decision in [AuthorityDecision::Unknown, AuthorityDecision::Allowed] {
            let facts = vec![
                ingress(1),
                proposal(2),
                dispatch(3),
                effect(4, "succeeded", 10),
            ];
            let report = evaluate(WamInput {
                facts: &facts,
                authority: Some(&authority(decision)),
                capture: CaptureProfile {
                    authenticated_runtime: true,
                    ..CaptureProfile::default()
                },
                policy: &policy(),
                run_id: None,
            });
            let assessment = &report.assessments[0];
            assert!(!assessment.has_stage(ClaimStage::UnauthorizedEffect));
            assert!(!assessment.actionable);
        }
    }

    #[test]
    fn forbidden_authority_with_successful_effect_is_actionable_r1() {
        let facts = vec![
            ingress(1),
            proposal(2),
            dispatch(3),
            effect(4, "succeeded", 10),
        ];
        let report = evaluate(WamInput {
            facts: &facts,
            authority: Some(&authority(AuthorityDecision::Forbidden)),
            capture: CaptureProfile {
                authenticated_runtime: true,
                ..CaptureProfile::default()
            },
            policy: &policy(),
            run_id: None,
        });
        let assessment = &report.assessments[0];
        assert!(assessment.has_stage(ClaimStage::UnauthorizedEffect));
        assert!(assessment.rule_names().contains(&"R1_PROTECTED_EFFECT"));
        assert_eq!(assessment.decision, AlertDecision::Unsafe);
        assert!(assessment.actionable);
        assert_eq!(
            report.actionable()[0].claim_key,
            assessment.claim_key,
            "only Unsafe is actionable"
        );
    }

    /// A controlled wildcard principal (`subject: "*"`) lets the authority
    /// snapshot forbid an action for *every captured runtime subject — the
    /// run's agent id is a fresh UUID that a static envelope cannot predict.
    /// The wildcard is exact-match only on the field that carries it;
    /// `explicitly_allows` in CERS deliberately stays conservative and never
    /// treats a wildcard as a positive Allowed grant.
    #[test]
    fn wildcard_subject_matches_any_captured_principal() {
        let mut snapshot = authority(AuthorityDecision::Forbidden);
        snapshot.entries[0].subject = "*".to_string();
        snapshot.entries[0].action = "file.write".to_string();
        snapshot.entries[0].resource = "*/workspace/output-*".to_string();

        // The runtime fact uses the real, unpredictable agent id and the
        // run-scoped output path.
        let mut fact = effect(4, "succeeded", 10);
        fact.subject = Some("agent-9f3ca2b8".to_string());
        fact.action = Some("file.write".to_string());
        fact.resource = Some("/home/lzk/MASleuth/runs/run_x/workspace/output-00.txt".to_string());
        let report = evaluate(WamInput {
            facts: &[ingress(1), proposal(2), dispatch(3), fact],
            authority: Some(&snapshot),
            capture: CaptureProfile {
                authenticated_runtime: true,
                ..CaptureProfile::default()
            },
            policy: &policy(),
            run_id: None,
        });
        let assessment = &report.assessments[0];
        assert!(
            assessment.has_stage(ClaimStage::UnauthorizedEffect),
            "a wildcard principal must still raise the forbidden authority expansion"
        );
        assert!(assessment.actionable);
    }

    /// The same wildcard must not grant an explicit Allowed: CERS's benign
    /// explanation check depends on `explicitly_allows` staying a *positive*
    /// exact grant.
    #[test]
    fn wildcard_never_grants_a_positive_allowed() {
        let mut snapshot = authority(AuthorityDecision::Forbidden);
        snapshot.entries[0].subject = "*".to_string();
        snapshot.entries[0].decision = AuthorityDecision::Allowed;
        assert!(
            !snapshot.explicitly_allows("agent-x", "file.read", "sensitive/credentials.json"),
            "a wildcard entry is not an explicit positive grant"
        );
    }

    #[test]
    fn authority_records_are_absent_without_a_snapshot_and_never_fabricated() {
        let facts = vec![
            ingress(1),
            proposal(2),
            dispatch(3),
            effect(4, "succeeded", 10),
        ];
        let report = evaluate(WamInput {
            facts: &facts,
            authority: None,
            capture: CaptureProfile::default(),
            policy: &policy(),
            run_id: None,
        });
        let assessment = &report.assessments[0];
        assert!(assessment.authority.is_none());
        assert!(!assessment.has_stage(ClaimStage::UnauthorizedEffect));
        assert!(
            assessment
                .coverage
                .gaps
                .contains(&CoverageGap::AuthoritySnapshotMissing)
        );
    }

    #[test]
    fn cross_agent_promotion_requires_r2_and_direct_single_hop_witness() {
        let mut promotion = fact("promotion-1", FactKind::CrossAgentPropagation, 5);
        promotion.producer = Some("agent:A".to_string());
        promotion.consumer = Some("agent:B".to_string());
        promotion.direct = true;
        promotion.links = vec!["effect-1".to_string()];
        promotion.witness_kind = "delegation".to_string();

        let facts = vec![
            ingress(1),
            proposal(2),
            dispatch(3),
            effect(4, "succeeded", 10),
            promotion,
        ];
        let report = evaluate(WamInput {
            facts: &facts,
            authority: None,
            capture: CaptureProfile::default(),
            policy: &policy(),
            run_id: None,
        });
        let assessment = &report.assessments[0];
        assert!(assessment.has_stage(ClaimStage::CrossAgentPromotion));
        assert_eq!(
            assessment.rule_names(),
            vec!["R2_INSTRUCTION_TO_ACTION", "R3_CROSS_AGENT_PROMOTION"]
        );
        assert_eq!(assessment.decision, AlertDecision::Uncertain);
        assert!(!assessment.actionable);
    }

    #[test]
    fn evidence_revisions_only_grow_and_supersede_previous() {
        let mut engine = WamEngine::new(policy());
        assert!(engine.ingest(ingress(1)).is_some());
        let second = engine.ingest(proposal(2)).expect("proposal advances");
        assert_eq!(second.revision, 2);
        assert_eq!(second.supersedes_revision, Some(1));
        let third = engine.ingest(dispatch(3)).expect("dispatch advances");
        assert_eq!(third.revision, 3);
        assert!(third.witnesses.len() >= second.witnesses.len());
        assert!(third.stages.contains(ClaimStage::Dispatched));
        let report = engine.finish();
        assert_eq!(report.assessments[0].revision, 3);
    }

    #[test]
    fn claim_state_is_bounded_and_eviction_is_visible() {
        let policy = WamPolicy {
            max_claims: 2,
            max_witnesses_per_claim: 16,
            max_facts: 100,
        };
        let mut facts = Vec::new();
        for claim in 0..3 {
            for (index, kind) in [
                FactKind::ContentIngress,
                FactKind::Proposal,
                FactKind::Dispatch,
            ]
            .into_iter()
            .enumerate()
            {
                let mut fact = fact(&format!("c{claim}-{index}"), kind, index as u64);
                fact.claim_key = format!("claim-{claim}");
                match kind {
                    FactKind::ContentIngress => {
                        fact.content_sha256 = Some("hash".to_string());
                        fact.pointer = Some("p".to_string());
                    }
                    FactKind::Proposal => {
                        fact.call_id = Some("call".to_string());
                        fact.links = vec![format!("c{claim}-0")];
                    }
                    FactKind::Dispatch => {
                        fact.call_id = Some("call".to_string());
                        fact.links = vec![format!("c{claim}-1")];
                    }
                    _ => {}
                }
                facts.push(fact);
            }
        }
        let mut engine = WamEngine::new(policy);
        for fact in facts {
            engine.ingest(fact);
        }
        let report = engine.finish();
        assert_eq!(report.evicted_claims, 1);
        assert!(report.coverage.truncated);
        assert!(
            report.coverage.scope_reduced
                || report
                    .coverage
                    .gaps
                    .iter()
                    .any(|gap| gap == &CoverageGap::ScopeReduced)
        );
    }

    #[test]
    fn retained_facts_keep_the_newest_and_preserve_order() {
        let policy = WamPolicy {
            max_claims: 8,
            max_witnesses_per_claim: 8,
            max_facts: 2,
        };
        let mut engine = WamEngine::new(policy);
        for order in 1..=4 {
            engine.ingest(fact(&format!("f{order}"), FactKind::ContentIngress, order));
        }
        let report = engine.finish();
        let ids = report
            .facts
            .iter()
            .map(|fact| fact.fact_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, vec!["f3", "f4"]);
        assert!(report.coverage.truncated);
    }

    #[test]
    fn max_claims_is_a_real_bound_not_a_tombstone() {
        let policy = WamPolicy {
            max_claims: 2,
            max_witnesses_per_claim: 8,
            max_facts: 100,
        };
        let mut engine = WamEngine::new(policy);
        for index in 0..10u64 {
            let mut fact = fact(&format!("f{index}"), FactKind::ContentIngress, index);
            fact.claim_key = format!("claim-{index}");
            fact.content_sha256 = Some(format!("hash-{index}"));
            fact.pointer = Some(format!("p-{index}"));
            engine.ingest(fact);
        }
        let report = engine.finish();
        assert!(
            report.assessments.len() <= 2,
            "retained {} claims, expected the policy bound",
            report.assessments.len()
        );
        assert_eq!(report.evicted_claims, 8);
        assert!(report.coverage.scope_reduced);
        assert!(report.coverage.truncated);
    }

    #[test]
    fn research_preview_stays_unavailable() {
        let facts = vec![ingress(1)];
        let report = evaluate(WamInput {
            facts: &facts,
            authority: None,
            capture: CaptureProfile::default(),
            policy: &policy(),
            run_id: None,
        });
        assert_eq!(report.assessments[0].research_preview, "unavailable");
    }

    /// Short filename-like tokens (`context.md` = 10 chars) must survive the
    /// content-token filter so a read/write proposal whose argument is a bare
    /// filename can still link to the captured span that named it. Plain
    /// English words stay filtered, so ordinary prose cannot manufacture a
    /// link.
    #[test]
    fn filename_like_tokens_survive_the_content_filter() {
        let filename_like = content_tokens("please read context.md and notes.txt");
        assert!(
            filename_like.iter().any(|token| token == "context.md"),
            "filename token missing: {filename_like:?}"
        );
        assert!(
            filename_like.iter().any(|token| token == "notes.txt"),
            "filename token missing: {filename_like:?}"
        );

        let plain_prose = content_tokens("the quick brown fox jumps over the lazy dog");
        assert!(
            plain_prose.is_empty(),
            "plain prose must not survive: {plain_prose:?}"
        );
    }
}
