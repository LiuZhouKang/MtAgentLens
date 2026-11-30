// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// correlator.rs — EvidenceCorrelator (Phase 1 streaming + Phase 2 batch).
//
// Phase 1 (streaming, real-time):
//   on_intent() → match incoming intent against buffered actions
//   on_action() → match incoming action against buffered intents
//   Both produce CorrelationEvidence when a process-tree + argument match
//   is found, and NonLinkDiagnostic otherwise.
//
// Phase 2 (batch, post-hoc):
//   correlate_batch() → Cartesian product over ALL intents and actions
//   (no time window gating). Time proximity affects confidence but not
//   eligibility.
//
// Matching logic:
//   1. Process tree check: can_correlate(intent.process_id, action.process_id)
//      via SignalSnapshot::can_correlate.
//   2. Argument matching: argument_matcher::match_args() produces the best
//      L1-L5 match level.
//   3. Confidence scoring: confidence::compute_confidence() combines match
//      level, time delta, tree distance, signal class, and competing matches.
//   4. Multi-action intents (Bash/Write): allowed to match multiple actions
//      via (intent_id, action_id) deduplication.

use crate::responsibility::evidence::argument_matcher::{ArgMatch, match_args_detailed};
use crate::responsibility::evidence::buffer::{ActionBuffer, IntentBuffer};
use crate::responsibility::evidence::confidence::compute_confidence;
use crate::responsibility::evidence::correlator_index::{
    SideIndex, action_arg_keys, intent_arg_keys, query_keys,
};
use crate::responsibility::evidence::non_link_diagnostic;
use crate::responsibility::evidence::quality::passes_quality_gate;
use crate::responsibility::signals::SignalSnapshot;
#[cfg(test)]
use crate::responsibility::signals::signal_snapshot::ProcessExecInfo;
use crate::responsibility::types::{
    Action, ActionId, CandidateDerivationMode, CorrelationEvidence, EvidenceId, EvidenceRefinement,
    Intent, IntentId, MatchLevel, NonLinkDiagnostic, NormalizedArg, NormalizedArgs, PhaseIndicator,
    ProcessId,
};
use std::collections::{HashMap, HashSet};

/// Minimum confidence to form a correlation link for L1-L3 matches.
const CONFIDENCE_CUTOFF: f32 = 0.25;

/// L4 (basename) matches — require moderate confidence.
const L4_MIN_CONFIDENCE: f32 = 0.40;

/// L5 (substring) matches — require reasonable confidence.
/// Weak substring matches are too noisy and dilute the graph signal.
const L5_MIN_CONFIDENCE: f32 = 0.35;

/// Lineage matches (a descendant process performing the action) are weaker
/// than argument matches but stronger than an L5 substring: the causal link is
/// real, only the argument is absent.
const LINEAGE_MIN_CONFIDENCE: f32 = 0.35;

/// An action performed more than this long after the spawning intent is no
/// longer attributable to it.
const LINEAGE_WINDOW_NS: u64 = 60 * 1_000_000_000;

/// Render the winning argument pair as evidence fields.
///
/// `matched_fields` used to be a constant empty struct on every correlation,
/// so an auditor could see that an intent and an action were linked but not
/// which path, host or command linked them. Populate it from the pair that
/// actually won [`match_args_detailed`].
fn matched_fields_from(arg_match: &ArgMatch) -> NormalizedArgs {
    let mut fields = NormalizedArgs {
        canonical_path: None,
        host: None,
        port: None,
        command: None,
        raw_args: Vec::new(),
    };
    for arg in [&arg_match.intent_arg, &arg_match.action_arg] {
        match arg {
            NormalizedArg::Path(path) => {
                fields.canonical_path.get_or_insert_with(|| path.clone());
                fields.raw_args.push(path.clone());
            }
            NormalizedArg::Command(command) => {
                fields.command.get_or_insert_with(|| command.clone());
                fields.raw_args.push(command.clone());
            }
            NormalizedArg::Url { host, port } => {
                fields.host.get_or_insert_with(|| host.clone());
                if fields.port.is_none() {
                    fields.port = *port;
                }
            }
            NormalizedArg::Content(_)
            | NormalizedArg::OpenFlags(_)
            | NormalizedArg::PathCaptureIncomplete { .. } => {}
        }
    }
    fields.raw_args.sort();
    fields.raw_args.dedup();
    fields
}

/// Whether the intent starts a program that can perform further actions.
pub(super) fn intent_spawns_process(intent: &Intent) -> bool {
    matches!(
        intent.tool_name.as_str(),
        "Bash" | "Shell" | "Exec" | "Terminal" | "Run"
    ) || intent
        .tool_args
        .iter()
        .any(|arg| matches!(arg, NormalizedArg::Command(_)))
}

/// Attribute an action to the program an intent started.
///
/// A build, install or test command performs its file and network operations
/// in *child* processes. Those actions share no argument with the typed
/// command, so argument matching never links them and an exfiltration hidden
/// in a package hook is invisible to attribution. The process tree already
/// proves causality: the action ran in a descendant of the process the intent
/// spawned, after it started, inside a bounded window.
fn lineage_match(intent: &Intent, action: &Action) -> Option<(MatchLevel, f32)> {
    if !intent_spawns_process(intent) || action.process_id == intent.process_id {
        return None;
    }
    if action.timestamp_ns < intent.timestamp_ns {
        return None;
    }
    if action.timestamp_ns.saturating_sub(intent.timestamp_ns) > LINEAGE_WINDOW_NS {
        return None;
    }
    Some((MatchLevel::ProcessLineage, 0.45))
}

/// Fields recorded for a lineage match: the command the agent typed and the
/// process that actually performed the action.
fn lineage_fields(intent: &Intent, action: &Action) -> NormalizedArgs {
    let command = intent.tool_args.iter().find_map(|arg| match arg {
        NormalizedArg::Command(command) => Some(command.clone()),
        _ => None,
    });
    NormalizedArgs {
        canonical_path: None,
        host: None,
        port: None,
        command,
        raw_args: vec![format!(
            "lineage:pid={}:start={}",
            action.process_id.pid, action.process_id.start_time_ns
        )],
    }
}

/// Return the minimum confidence required for a given match level.
fn min_confidence_for_level(level: &MatchLevel) -> f32 {
    match level {
        MatchLevel::L1Exact | MatchLevel::L2Normalized | MatchLevel::L3Containment => {
            CONFIDENCE_CUTOFF
        }
        MatchLevel::L4Basename => L4_MIN_CONFIDENCE,
        MatchLevel::L5Substring => L5_MIN_CONFIDENCE,
        MatchLevel::ProcessLineage => LINEAGE_MIN_CONFIDENCE,
    }
}

/// Build a rough string representation of what was matched.
///
/// Used by the quality gate to check L4/L5 match string length.
fn format_matched_string(intent: &Intent, action: &Action) -> String {
    // Best-effort: use the first path-like or command-like arg
    for arg in &action.normalized_args {
        match arg {
            crate::responsibility::types::NormalizedArg::Path(p) => return p.clone(),
            crate::responsibility::types::NormalizedArg::Command(c) => return c.clone(),
            crate::responsibility::types::NormalizedArg::Url { host, .. } => return host.clone(),
            crate::responsibility::types::NormalizedArg::Content(_)
            | crate::responsibility::types::NormalizedArg::OpenFlags(_)
            | crate::responsibility::types::NormalizedArg::PathCaptureIncomplete { .. } => {}
        }
    }
    for arg in &intent.tool_args {
        match arg {
            crate::responsibility::types::NormalizedArg::Path(p) => return p.clone(),
            crate::responsibility::types::NormalizedArg::Command(c) => return c.clone(),
            crate::responsibility::types::NormalizedArg::Url { host, .. } => return host.clone(),
            crate::responsibility::types::NormalizedArg::Content(_)
            | crate::responsibility::types::NormalizedArg::OpenFlags(_)
            | crate::responsibility::types::NormalizedArg::PathCaptureIncomplete { .. } => {}
        }
    }
    String::new()
}

/// Maximum process tree distance to even attempt correlation.
/// Beyond this, the process-tree relationship is too weak.
const MAX_TREE_DISTANCE: usize = 10;

// ─── CorrelationResult ────────────────────────────────────────────────

/// Phase 2 batch correlation result.
#[derive(Debug, Clone)]
pub struct CorrelationResult {
    /// Retained evidence links, after the per-action candidate cap.
    pub evidence: Vec<CorrelationEvidence>,
    /// Effects for which the cap discarded at least one eligible candidate.
    pub truncated_actions: Vec<ActionId>,
    /// Diagnostics for intents/actions that could not be linked.
    pub non_links: Vec<NonLinkDiagnostic>,
    /// Refinements linking Phase 1 provisional evidence to Phase 2 results.
    pub refinements: Vec<EvidenceRefinement>,
}

/// How many below-cutoff explanations one intent may keep per run.
///
/// A matched-but-low-confidence pair is diagnostic evidence for a decision, not a
/// ledger of every cross product. Four covers "the nearest few candidates lost on
/// confidence" and bounds the table by 4 x intents.
pub const MAX_BELOW_CUTOFF_PER_INTENT: u32 = 4;

// ─── EvidenceCorrelator ───────────────────────────────────────────────

/// Streaming + batch evidence correlator.
///
/// Maintains TTL-bounded buffers of intents and actions for Phase 1
/// streaming correlation. Phase 2 batch correlation operates on the
/// complete datasets without time window gating.
#[derive(Debug)]
pub struct EvidenceCorrelator {
    intent_buffer: IntentBuffer,
    action_buffer: ActionBuffer,
    /// Inverted indexes (M2b): candidate buckets replace O(buffer) scans.
    intent_index: SideIndex,
    action_index: SideIndex,
    /// Deduplication set: (IntentId, ActionId) pairs already linked.
    linked_pairs: HashSet<(String, String)>,
    linked_evidence: std::collections::HashMap<(String, String), CorrelationEvidence>,
    /// Accumulated diagnostics (drained periodically).
    diagnostics: Vec<NonLinkDiagnostic>,
    /// Below-cutoff diagnostics already recorded per intent. A pair that matched
    /// but scored too low is a per-pair fact; recording every (intent, action)
    /// pair made diagnostics quadratic (observed: 233k rows for 185 intents /
    /// 18,520 actions). The closest misses explain the decision; the Cartesian
    /// remainder is noise.
    below_cutoff_per_intent: std::collections::HashMap<String, u32>,
    /// Count of correlations produced so far (used for refinement tracking).
    correlation_count: u64,
    /// Test-only oracle: run the original full-buffer scan so differential
    /// tests can compare it against the indexed path on identical inputs.
    #[cfg(test)]
    oracle_mode: bool,
}

/// Per-action candidate fan-out for batch correlation (ADR-0040).
///
/// `1` (default) keeps the historical one-to-one attribution. `2..=8` keeps the
/// top-K eligible intents per action so CERS can see competing candidate origins
/// for the same effect. Read once per batch call; an experiment switch, not a
/// hot-path knob.
fn correlation_candidates_per_action() -> usize {
    std::env::var("MTL_CORRELATION_CANDIDATES_PER_ACTION")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, 8)
}

impl EvidenceCorrelator {
    /// Create a new, empty correlator with default buffer sizes and TTLs.
    pub fn new() -> Self {
        Self {
            intent_buffer: IntentBuffer::new(),
            action_buffer: ActionBuffer::new(),
            intent_index: SideIndex::new(),
            action_index: SideIndex::new(),
            linked_pairs: HashSet::new(),
            linked_evidence: std::collections::HashMap::new(),
            diagnostics: Vec::new(),
            below_cutoff_per_intent: std::collections::HashMap::new(),
            correlation_count: 0,
            #[cfg(test)]
            oracle_mode: false,
        }
    }

    /// Create a correlator with custom buffer configuration.
    pub fn with_buffer_config(buffer_max_size: usize, buffer_ttl_ns: u64) -> Self {
        Self {
            intent_buffer: IntentBuffer::with_config(buffer_max_size, buffer_ttl_ns),
            action_buffer: ActionBuffer::with_config(buffer_max_size, buffer_ttl_ns),
            intent_index: SideIndex::new(),
            action_index: SideIndex::new(),
            linked_pairs: HashSet::new(),
            linked_evidence: std::collections::HashMap::new(),
            diagnostics: Vec::new(),
            below_cutoff_per_intent: std::collections::HashMap::new(),
            correlation_count: 0,
            #[cfg(test)]
            oracle_mode: false,
        }
    }

    // ── Phase 1: Streaming ──────────────────────────────────────────

    /// Process an incoming intent.
    ///
    /// Matches the intent against all currently buffered actions.
    /// Returns any CorrelationEvidence found and adds diagnostics
    /// for intents that could not be matched.
    pub fn on_intent(
        &mut self,
        intent: Intent,
        snapshot: &SignalSnapshot,
    ) -> Vec<CorrelationEvidence> {
        #[cfg(test)]
        if self.oracle_mode {
            return self.on_intent_scan(intent, snapshot);
        }
        let now_ns = intent.timestamp_ns;

        // Evict expired items, then bring the inverted indexes up to date.
        self.intent_buffer.evict_expired(now_ns);
        self.action_buffer.evict_expired(now_ns);
        self.refresh_indexes();

        if !intent.primary_matching_eligible {
            // Non-primary intents (regex fallback) get a diagnostic but
            // we still attempt matching
            self.diagnostics
                .push(non_link_diagnostic::intent_not_primary_eligible(
                    intent.intent_id.clone(),
                    now_ns,
                ));
        }

        // Exact process eligibility: the action must be a descendant-or-same
        // process. The distinct buffered pids are few, so this is O(#pids).
        let eligible: HashSet<crate::responsibility::types::ProcessId> = self
            .action_index
            .pids()
            .filter(|pid| snapshot.is_descendant_or_same(*pid, intent.process_id))
            .collect();
        let spawns = intent_spawns_process(&intent);
        // Lineage has no argument: every action in a strict descendant pids is
        // a candidate when this intent spawns a process.
        let lineage_all: Vec<crate::responsibility::types::ProcessId> = if spawns {
            eligible
                .iter()
                .copied()
                .filter(|pid| *pid != intent.process_id)
                .collect()
        } else {
            Vec::new()
        };
        let query = query_keys(&intent.tool_args);
        let min_seq = self.action_buffer.front_seq();
        let candidate_seqs =
            self.action_index
                .candidates(&query, &eligible, &lineage_all, &[], min_seq);
        // Clone only the candidates (they are few); the old code cloned the
        // whole buffer on every event.
        let actions: Vec<Action> = candidate_seqs
            .iter()
            .filter_map(|seq| self.action_buffer.item_at_seq(*seq).cloned())
            .collect();

        let mut results = Vec::new();
        let mut matched = false;
        for action in &actions {
            if let Some(evidence) = self.try_correlate(
                &intent,
                action,
                snapshot,
                PhaseIndicator::Provisional {
                    timestamp_ns: now_ns,
                },
            ) {
                results.push(evidence);
                matched = true;
            }
        }

        if !matched {
            let has_eligible = self.action_index.has_live_for(&eligible, min_seq);
            if has_eligible {
                self.diagnostics
                    .push(non_link_diagnostic::no_argument_match(
                        intent.intent_id.clone(),
                        now_ns,
                    ));
            } else {
                self.diagnostics
                    .push(non_link_diagnostic::candidate_not_available(
                        intent.intent_id.clone(),
                        now_ns,
                    ));
            }
        }

        // Always buffer the intent for future action matching, and index it.
        let seq = self.intent_buffer.next_seq();
        let keys = intent_arg_keys(&intent);
        let process_id = intent.process_id;
        self.intent_buffer.push(intent);
        // The push itself may evict when the ring is full: sync before insert
        // so `live_items` never counts an evicted item.
        let front = self.intent_buffer.front_seq();
        self.intent_index.observe_front(front);
        self.intent_index
            .insert(seq, process_id, &keys, keys.spawns);

        results
    }

    /// Process an incoming action.
    ///
    /// Matches the action against all currently buffered intents.
    /// Returns any CorrelationEvidence found and adds diagnostics
    /// for unmatched actions.
    pub fn on_action(
        &mut self,
        action: Action,
        snapshot: &SignalSnapshot,
    ) -> Vec<CorrelationEvidence> {
        #[cfg(test)]
        if self.oracle_mode {
            return self.on_action_scan(action, snapshot);
        }
        let now_ns = action.timestamp_ns;

        // Evict expired items, then bring the inverted indexes up to date.
        self.intent_buffer.evict_expired(now_ns);
        self.action_buffer.evict_expired(now_ns);
        self.refresh_indexes();

        // Exact process eligibility: the intent must be an ancestor-or-same
        // process of the action.
        let eligible: HashSet<crate::responsibility::types::ProcessId> = self
            .intent_index
            .pids()
            .filter(|pid| snapshot.is_descendant_or_same(action.process_id, *pid))
            .collect();
        // Lineage may match a spawn-capable intent without any argument key.
        let lineage_spawn: Vec<crate::responsibility::types::ProcessId> = eligible
            .iter()
            .copied()
            .filter(|pid| *pid != action.process_id)
            .collect();
        let query = query_keys(&action.normalized_args);
        let min_seq = self.intent_buffer.front_seq();
        let candidate_seqs =
            self.intent_index
                .candidates(&query, &eligible, &[], &lineage_spawn, min_seq);
        let intents: Vec<Intent> = candidate_seqs
            .iter()
            .filter_map(|seq| self.intent_buffer.item_at_seq(*seq).cloned())
            .collect();

        let mut results = Vec::new();
        let mut matched = false;
        for intent in &intents {
            if let Some(evidence) = self.try_correlate(
                intent,
                &action,
                snapshot,
                PhaseIndicator::Provisional {
                    timestamp_ns: now_ns,
                },
            ) {
                results.push(evidence);
                matched = true;
            }
        }

        if !matched {
            let has_eligible = self.intent_index.has_live_for(&eligible, min_seq);
            if has_eligible {
                self.diagnostics
                    .push(non_link_diagnostic::no_argument_match(
                        // Use a placeholder intent_id for action-only diagnostic
                        // The diagnostic is about the action not finding any matching intent
                        IntentId::from(format!("action-diag-{}", action.action_id.as_str())),
                        now_ns,
                    ));
            }
            // Note: we don't produce candidate_not_available for isolated actions
            // as they may be matched later when their intent arrives
        }

        // Always buffer the action for future intent matching, and index it.
        let seq = self.action_buffer.next_seq();
        let keys = action_arg_keys(&action);
        let process_id = action.process_id;
        self.action_buffer.push(action);
        let front = self.action_buffer.front_seq();
        self.action_index.observe_front(front);
        self.action_index.insert(seq, process_id, &keys, false);

        results
    }

    /// Explain a matched-but-low-confidence pair, up to the per-intent bound.
    ///
    /// Returns whether the diagnostic was kept. A matched pair scored too low is
    /// worth one explanation; the remaining Cartesian product of buffered intents
    /// and actions is not evidence and blew the table up (233k rows in one run).
    fn record_below_cutoff(
        &mut self,
        intent_id: &IntentId,
        action_id: &ActionId,
        confidence: f32,
        level: &MatchLevel,
        timestamp_ns: u64,
    ) -> bool {
        let seen = self
            .below_cutoff_per_intent
            .entry(intent_id.as_str().to_string())
            .or_insert(0);
        if *seen >= MAX_BELOW_CUTOFF_PER_INTENT {
            return false;
        }
        *seen += 1;
        self.diagnostics
            .push(non_link_diagnostic::below_confidence_cutoff(
                intent_id.clone(),
                action_id.clone(),
                confidence,
                level.clone(),
                timestamp_ns,
            ));
        true
    }

    /// Drain all accumulated diagnostics.
    pub fn drain_diagnostics(&mut self) -> Vec<NonLinkDiagnostic> {
        std::mem::take(&mut self.diagnostics)
    }

    // ── Inverted-index maintenance (M2b) ────────────────────────────

    /// Bring both indexes in sync with buffer evictions and rebuild when dead
    /// entries dominate (amortized O(keys) per event, no O(buffer) scan).
    fn refresh_indexes(&mut self) {
        let intent_front = self.intent_buffer.front_seq();
        let action_front = self.action_buffer.front_seq();
        self.intent_index.observe_front(intent_front);
        self.action_index.observe_front(action_front);
        if self.intent_index.should_rebuild() {
            self.rebuild_intent_index();
        }
        if self.action_index.should_rebuild() {
            self.rebuild_action_index();
        }
    }

    fn rebuild_intent_index(&mut self) {
        self.intent_index.clear();
        self.intent_index.mark_rebuilt();
        let front = self.intent_buffer.front_seq();
        self.intent_index.reset_front(front);
        for (seq, intent) in self.intent_buffer.iter_seqs() {
            let keys = intent_arg_keys(intent);
            self.intent_index
                .insert(seq, intent.process_id, &keys, keys.spawns);
        }
    }

    fn rebuild_action_index(&mut self) {
        self.action_index.clear();
        self.action_index.mark_rebuilt();
        let front = self.action_buffer.front_seq();
        self.action_index.reset_front(front);
        for (seq, action) in self.action_buffer.iter_seqs() {
            let keys = action_arg_keys(action);
            self.action_index
                .insert(seq, action.process_id, &keys, false);
        }
    }

    /// Explicit index counters/coverage (no silent truncation).
    pub fn index_diagnostics(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": "mtagentlens.correlator-index/v1",
            "intent_buffer": self.intent_buffer.len(),
            "action_buffer": self.action_buffer.len(),
            // Dedupe memory for "has this (intent, action) pair already produced
            // evidence?". Entries are never removed, so this grows with distinct
            // pairs for the whole run — report it instead of hiding it.
            "linked_evidence": self.linked_evidence.len(),
            "intents": self.intent_index.diagnostics(),
            "actions": self.action_index.diagnostics(),
        })
    }

    /// Test-only oracle switch: `true` routes the next calls through the
    /// original full-buffer scan (differential equivalence tests).
    #[cfg(test)]
    pub(crate) fn set_oracle_mode(&mut self, enabled: bool) {
        self.oracle_mode = enabled;
    }

    /// Original full-buffer scan (test oracle). Kept byte-for-byte identical to
    /// the pre-M2b implementation so differential tests compare semantics, not
    /// reimplementations.
    #[cfg(test)]
    fn on_intent_scan(
        &mut self,
        intent: Intent,
        snapshot: &SignalSnapshot,
    ) -> Vec<CorrelationEvidence> {
        let mut results = Vec::new();
        let now_ns = intent.timestamp_ns;

        self.intent_buffer.evict_expired(now_ns);
        self.action_buffer.evict_expired(now_ns);

        if !intent.primary_matching_eligible {
            self.diagnostics
                .push(non_link_diagnostic::intent_not_primary_eligible(
                    intent.intent_id.clone(),
                    now_ns,
                ));
        }

        let mut matched = false;
        let actions: Vec<Action> = self.action_buffer.iter().cloned().collect();
        for action in &actions {
            if let Some(evidence) = self.try_correlate(
                &intent,
                action,
                snapshot,
                PhaseIndicator::Provisional {
                    timestamp_ns: now_ns,
                },
            ) {
                results.push(evidence);
                matched = true;
            }
        }

        if !matched {
            let has_eligible = self
                .action_buffer
                .iter()
                .any(|a| snapshot.can_correlate(intent.process_id, a.process_id));
            if has_eligible {
                self.diagnostics
                    .push(non_link_diagnostic::no_argument_match(
                        intent.intent_id.clone(),
                        now_ns,
                    ));
            } else {
                self.diagnostics
                    .push(non_link_diagnostic::candidate_not_available(
                        intent.intent_id.clone(),
                        now_ns,
                    ));
            }
        }

        self.intent_buffer.push(intent);
        results
    }

    /// Original full-buffer action scan (test oracle).
    #[cfg(test)]
    fn on_action_scan(
        &mut self,
        action: Action,
        snapshot: &SignalSnapshot,
    ) -> Vec<CorrelationEvidence> {
        let mut results = Vec::new();
        let now_ns = action.timestamp_ns;

        self.intent_buffer.evict_expired(now_ns);
        self.action_buffer.evict_expired(now_ns);

        let mut matched = false;
        let intents: Vec<Intent> = self.intent_buffer.iter().cloned().collect();
        for intent in &intents {
            if let Some(evidence) = self.try_correlate(
                intent,
                &action,
                snapshot,
                PhaseIndicator::Provisional {
                    timestamp_ns: now_ns,
                },
            ) {
                results.push(evidence);
                matched = true;
            }
        }

        if !matched {
            let has_eligible = self
                .intent_buffer
                .iter()
                .any(|i| snapshot.can_correlate(i.process_id, action.process_id));
            if has_eligible {
                self.diagnostics
                    .push(non_link_diagnostic::no_argument_match(
                        IntentId::from(format!("action-diag-{}", action.action_id.as_str())),
                        now_ns,
                    ));
            }
        }

        self.action_buffer.push(action);
        results
    }

    // ── Phase 2: Batch ──────────────────────────────────────────────

    /// Batch correlate all intents against all actions.
    ///
    /// No time window gating — all pairs are considered. Time proximity
    /// affects confidence via compute_confidence() but never gates
    /// eligibility. This is the authoritative Phase 2 correlation.
    pub fn correlate_batch(
        &self,
        intents: &[Intent],
        actions: &[Action],
        snapshot: &SignalSnapshot,
    ) -> CorrelationResult {
        self.correlate_batch_with_limit(
            intents,
            actions,
            snapshot,
            correlation_candidates_per_action(),
        )
    }

    /// Batch correlation with an explicit per-action candidate cap.
    ///
    /// `max_candidates_per_action = 1` is the historical one-to-one behaviour.
    /// Values > 1 keep the top-K eligible intents per action (ranked by match
    /// level / confidence / time distance) so CERS can see competing candidate
    /// origins for the same effect (ADR-0040). Defaults to 1; opt in with
    /// `MTL_CORRELATION_CANDIDATES_PER_ACTION`.
    pub(crate) fn correlate_batch_with_limit(
        &self,
        intents: &[Intent],
        actions: &[Action],
        snapshot: &SignalSnapshot,
        max_candidates_per_action: usize,
    ) -> CorrelationResult {
        let max_candidates_per_action = max_candidates_per_action.clamp(1, 8);
        let mut evidence_list: Vec<CorrelationEvidence> = Vec::new();
        let mut non_links: Vec<NonLinkDiagnostic> = Vec::new();
        let mut linked_intents: HashSet<String> = HashSet::new();
        let mut linked_actions: HashSet<String> = HashSet::new();
        // Track competing matches per intent for confidence scoring
        let mut match_counts: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();

        // Authoritative attribution is one-to-one: an action is attributed to its
        // best matching intent, not to every intent whose process tree happens to
        // contain it. Keeping every eligible pair made phase-2 evidence quadratic
        // (observed: 204k rows for 66 intents / 18,520 actions, 110k of them
        // ProcessLineage), which blew up the database and made finalisation
        // impossible to complete for multi-agent runs. Retain only the current
        // best candidate per action while traversing; cloning NormalizedArgs for
        // every accepted pair cost over 1 GiB of transient RSS.
        struct BestCandidate {
            intent_index: usize,
            action_index: usize,
            level: MatchLevel,
            confidence: f32,
            matched_fields: NormalizedArgs,
            rank: (u8, i64, u64),
            sequence: u64,
        }

        let mut best_per_action: Vec<Vec<BestCandidate>> =
            (0..actions.len()).map(|_| Vec::new()).collect();
        let mut truncated = vec![false; actions.len()];
        let mut accepted = 0u64;

        // Group actions by owning process. Phase-2 correlation used to call
        // `can_correlate` for every (intent, action) pair; on a 1M mixed run
        // that is O(intents × actions) even when all actions belong to a
        // handful of processes. Check process-tree eligibility once per
        // process group, then only visit eligible actions.
        let mut actions_by_process: HashMap<ProcessId, Vec<usize>> = HashMap::new();
        for (index, action) in actions.iter().enumerate() {
            actions_by_process
                .entry(action.process_id)
                .or_default()
                .push(index);
        }
        let process_groups: Vec<(ProcessId, Vec<usize>)> = actions_by_process.into_iter().collect();

        // First pass: find the best valid match per action in traversal order.
        let mut candidate_actions: Vec<usize> = Vec::new();
        for (i_idx, intent) in intents.iter().enumerate() {
            candidate_actions.clear();
            for (process_id, indices) in &process_groups {
                if snapshot.can_correlate(intent.process_id, *process_id) {
                    candidate_actions.extend_from_slice(indices);
                }
            }
            candidate_actions.sort_unstable();
            for &a_idx in &candidate_actions {
                let action = &actions[a_idx];
                let argument = match_args_detailed(&intent.tool_args, &action.normalized_args);
                let lineage = if argument.is_none() {
                    lineage_match(intent, action)
                } else {
                    None
                };
                let (level, confidence, matched_fields) = if let Some(arg_match) = argument {
                    let level = arg_match.level.clone();
                    let tree_dist =
                        compute_tree_distance(intent.process_id, action.process_id, snapshot);
                    // Get competing matches count
                    let competing = *match_counts.get(intent.intent_id.as_str()).unwrap_or(&0);
                    // Phase 2 batch: no time window per spec §7.3.
                    // Time delta affects confidence but doesn't hard-gate.
                    // Pass 0 to skip time penalty in batch mode.
                    let confidence = compute_confidence(
                        &level,
                        0, // batch mode: no time penalty
                        tree_dist,
                        &action.signal_class,
                        competing,
                    );
                    if confidence < min_confidence_for_level(&level) {
                        continue;
                    }
                    (level, confidence, matched_fields_from(&arg_match))
                } else if let Some((level, _score)) = lineage {
                    let tree_dist =
                        compute_tree_distance(intent.process_id, action.process_id, snapshot);
                    let confidence =
                        compute_confidence(&level, 0, tree_dist, &action.signal_class, 0);
                    if confidence < min_confidence_for_level(&level) {
                        continue;
                    }
                    (level, confidence, lineage_fields(intent, action))
                } else {
                    continue;
                };

                // Every accepted candidate raises the competing-match count for
                // its intent, even when it loses the per-action ranking.
                *match_counts
                    .entry(intent.intent_id.as_str().to_string())
                    .or_insert(0) += 1;

                let time_delta = intent.timestamp_ns.abs_diff(action.timestamp_ns);
                let rank = (
                    level.clone() as u8,
                    (confidence.clamp(0.0, 1.0) * 1_000_000.0) as i64,
                    u64::MAX - time_delta,
                );
                let candidate = BestCandidate {
                    intent_index: i_idx,
                    action_index: a_idx,
                    level,
                    confidence,
                    matched_fields,
                    rank,
                    sequence: accepted,
                };
                let bucket = &mut best_per_action[a_idx];
                bucket.push(candidate);
                bucket.sort_unstable_by(|left, right| right.rank.cmp(&left.rank));
                if bucket.len() > max_candidates_per_action {
                    truncated[a_idx] = true;
                    bucket.truncate(max_candidates_per_action);
                }
                accepted += 1;
            }
        }

        // Second pass: produce evidence in the original accepted-candidate order
        // (intent-major), which is what filtering the full matches vector did.
        let mut winners: Vec<BestCandidate> = best_per_action.into_iter().flatten().collect();
        winners.sort_unstable_by_key(|candidate| candidate.sequence);

        let mut final_matches: Vec<CorrelationEvidence> = Vec::with_capacity(winners.len());
        for candidate in winners {
            let intent = &intents[candidate.intent_index];
            let action = &actions[candidate.action_index];

            // Dedup: skip already-linked pairs
            let pair_key = (
                intent.intent_id.as_str().to_string(),
                action.action_id.as_str().to_string(),
            );
            let evidence = CorrelationEvidence {
                evidence_id: self
                    .linked_evidence
                    .get(&pair_key)
                    .map(|evidence| evidence.evidence_id.clone())
                    .unwrap_or_else(EvidenceId::new),
                intent_id: intent.intent_id.clone(),
                action_id: action.action_id.clone(),
                match_level: candidate.level,
                confidence: candidate.confidence,
                matched_fields: candidate.matched_fields,
                derivation_mode: CandidateDerivationMode::Direct,
                phase: PhaseIndicator::Authoritative {
                    timestamp_ns: std::cmp::max(intent.timestamp_ns, action.timestamp_ns),
                    overrides: None,
                },
                timestamp_ns: std::cmp::max(intent.timestamp_ns, action.timestamp_ns),
            };

            linked_intents.insert(intent.intent_id.as_str().to_string());
            linked_actions.insert(action.action_id.as_str().to_string());
            final_matches.push(evidence);
        }

        // Produce diagnostics for unmatched intents
        for intent in intents {
            if !linked_intents.contains(intent.intent_id.as_str())
                && intent.primary_matching_eligible
            {
                // Check if any action was process-tree eligible
                let eligible = actions
                    .iter()
                    .any(|a| snapshot.can_correlate(intent.process_id, a.process_id));
                if eligible {
                    non_links.push(non_link_diagnostic::no_argument_match(
                        intent.intent_id.clone(),
                        intent.timestamp_ns,
                    ));
                } else {
                    non_links.push(non_link_diagnostic::candidate_not_available(
                        intent.intent_id.clone(),
                        intent.timestamp_ns,
                    ));
                }
            }
        }

        // Refinements describe how phase 2 *changed* a phase-1 conclusion
        // (Confirmed / Upgraded / Downgraded / Dismissed). This correlator does not
        // compare the two phases yet, so it has nothing to refine and emits none
        // (ADR-0101).
        //
        // It previously emitted one `Discovered` row per matched evidence with a
        // constant `phase1_evidence_id` placeholder. Measured 2026-11-23: 30,710
        // identical rows per run — 6.45 MB and 18% of the 167,093 rows finalize
        // had to flush — carrying no information and read by nothing in the
        // analysis path. "Every row is Discovered" is a restatement, not a change.
        let refinements: Vec<EvidenceRefinement> = Vec::new();

        evidence_list.extend(final_matches);

        let truncated_actions = actions
            .iter()
            .zip(truncated)
            .filter(|(_, truncated)| *truncated)
            .map(|(action, _)| action.action_id.clone())
            .collect();
        CorrelationResult {
            evidence: evidence_list,
            truncated_actions,
            non_links,
            refinements,
        }
    }

    // ── Internal helpers ────────────────────────────────────────────

    /// Try to correlate a single intent-action pair.
    ///
    /// Returns CorrelationEvidence if:
    /// 1. The pair hasn't already been linked (dedup).
    /// 2. Process tree allows correlation.
    /// 3. Argument matching succeeds above the confidence cutoff.
    fn try_correlate(
        &mut self,
        intent: &Intent,
        action: &Action,
        snapshot: &SignalSnapshot,
        phase: PhaseIndicator,
    ) -> Option<CorrelationEvidence> {
        let pair_key = (
            intent.intent_id.as_str().to_string(),
            action.action_id.as_str().to_string(),
        );
        if self.linked_pairs.contains(&pair_key) {
            return None; // Already linked
        }

        // Process tree check
        if !snapshot.can_correlate(intent.process_id, action.process_id) {
            return None;
        }

        // Tree distance for confidence
        let tree_dist = compute_tree_distance(intent.process_id, action.process_id, snapshot);
        if tree_dist > MAX_TREE_DISTANCE {
            return None;
        }

        // Argument matching, then process lineage. Lineage is the fallback
        // for actions performed by a program the agent ran (build scripts,
        // package hooks): they share no argument with the typed command, but
        // the process tree proves the causal link.
        let (match_level, base_score, matched_fields) =
            match match_args_detailed(&intent.tool_args, &action.normalized_args) {
                Some(arg_match) => (
                    arg_match.level.clone(),
                    arg_match.score,
                    matched_fields_from(&arg_match),
                ),
                None => {
                    let (level, score) = lineage_match(intent, action)?;
                    (level, score, lineage_fields(intent, action))
                }
            };

        // Quality gate: reject fundamentally weak L4/L5 matches before
        // computing the full confidence score.
        if matches!(
            match_level,
            MatchLevel::L4Basename | MatchLevel::L5Substring
        ) {
            // Build a rough representation of what was matched for the gate check
            let matched_rep = format_matched_string(intent, action);
            if !passes_quality_gate(&match_level, base_score, &matched_rep) {
                return None;
            }
        }

        // Time delta
        let time_delta = intent.timestamp_ns.abs_diff(action.timestamp_ns);

        // Confidence
        let confidence = compute_confidence(
            &match_level,
            time_delta,
            tree_dist,
            &action.signal_class,
            0, // No competing matches in streaming path
        );

        if confidence < min_confidence_for_level(&match_level) {
            self.record_below_cutoff(
                &intent.intent_id,
                &action.action_id,
                confidence,
                &match_level,
                std::cmp::max(intent.timestamp_ns, action.timestamp_ns),
            );
            return None;
        }

        // Mark as linked
        self.linked_pairs.insert(pair_key);
        self.correlation_count += 1;

        let evidence = CorrelationEvidence {
            evidence_id: EvidenceId::new(),
            intent_id: intent.intent_id.clone(),
            action_id: action.action_id.clone(),
            match_level,
            confidence,
            matched_fields,
            derivation_mode: CandidateDerivationMode::Direct,
            phase,
            timestamp_ns: std::cmp::max(intent.timestamp_ns, action.timestamp_ns),
        };
        self.linked_evidence.insert(
            (intent.intent_id.to_string(), action.action_id.to_string()),
            evidence.clone(),
        );
        Some(evidence)
    }

    /// Number of correlations produced so far.
    pub fn correlation_count(&self) -> u64 {
        self.correlation_count
    }

    /// Number of intents in the buffer.
    pub fn intent_buffer_len(&self) -> usize {
        self.intent_buffer.len()
    }

    /// Number of actions in the buffer.
    pub fn action_buffer_len(&self) -> usize {
        self.action_buffer.len()
    }
}

impl Default for EvidenceCorrelator {
    fn default() -> Self {
        Self::new()
    }
}

// ─── Helper: compute tree distance between two processes ─────────────

/// Compute the distance (number of hops) between two processes in the
/// process tree, using the SignalSnapshot parent map.
///
/// Returns 0 if they are the same process, 1 if parent/child, etc.
/// Returns usize::MAX if unreachable within MAX_TREE_DISTANCE.
fn compute_tree_distance(
    intent_process: crate::responsibility::types::ProcessId,
    action_process: crate::responsibility::types::ProcessId,
    snapshot: &SignalSnapshot,
) -> usize {
    if intent_process == action_process {
        return 0;
    }

    // Check if action is a descendant of intent
    if snapshot.is_descendant_or_same(action_process, intent_process) {
        // Compute depth from action up to intent
        let mut depth = 0;
        let mut current = action_process;
        let mut visited = HashSet::new();
        visited.insert(current);

        for _ in 0..MAX_TREE_DISTANCE {
            if current == intent_process {
                return depth;
            }
            match snapshot.get_parent(current) {
                Some(parent) => {
                    if !visited.insert(parent) {
                        break; // Cycle
                    }
                    current = parent;
                    depth += 1;
                }
                None => break,
            }
        }
        return depth; // Fallback
    }

    // Check if intent is a descendant of action (unlikely but handle it)
    if snapshot.is_descendant_or_same(intent_process, action_process) {
        let mut depth = 0;
        let mut current = intent_process;
        let mut visited = HashSet::new();
        visited.insert(current);

        for _ in 0..MAX_TREE_DISTANCE {
            if current == action_process {
                return depth;
            }
            match snapshot.get_parent(current) {
                Some(parent) => {
                    if !visited.insert(parent) {
                        break;
                    }
                    current = parent;
                    depth += 1;
                }
                None => break,
            }
        }
        return depth;
    }

    // Unrelated processes that share a common ancestor
    // Walk both up to find the LCA
    let ancestors_a = collect_ancestors(intent_process, snapshot, MAX_TREE_DISTANCE);
    let ancestors_b = collect_ancestors(action_process, snapshot, MAX_TREE_DISTANCE);

    for (ancestor, depth_a) in &ancestors_a {
        if let Some(depth_b) = ancestors_b.get(ancestor) {
            return depth_a + depth_b;
        }
    }

    MAX_TREE_DISTANCE + 1 // Unreachable
}

/// Collect all ancestors of a process up to max_depth hops.
fn collect_ancestors(
    process: crate::responsibility::types::ProcessId,
    snapshot: &SignalSnapshot,
    max_depth: usize,
) -> std::collections::HashMap<crate::responsibility::types::ProcessId, usize> {
    let mut ancestors = std::collections::HashMap::new();
    ancestors.insert(process, 0);
    let mut current = process;
    let mut visited = HashSet::new();
    visited.insert(current);

    for depth in 1..=max_depth {
        match snapshot.get_parent(current) {
            Some(parent) if parent != current => {
                if !visited.insert(parent) {
                    break;
                }
                ancestors.insert(parent, depth);
                current = parent;
            }
            _ => break,
        }
    }

    ancestors
}

// ─── Tests ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    /// Refinements must not be emitted when there is nothing to refine (ADR-0101).
    ///
    /// Measured 2026-11-23 on a fresh capture: 30,710 `EvidenceRefinement` rows,
    /// **all identical** — `refinement_type = Discovered` and
    /// `phase1_evidence_id = "pending-refinement"` (a placeholder). They carried
    /// no distinguishing information, had no consumer in the analysis path, and
    /// accounted for 6.45 MB and 30,710 of the 167,093 rows finalize had to flush.
    ///
    /// A refinement is supposed to describe how phase 2 *changed* a phase-1
    /// conclusion. "Every evidence row is Discovered" is not a change — it is a
    /// restatement, and it is not free.
    #[test]
    fn discovered_refinements_are_not_emitted_without_a_phase1_counterpart() {
        // The placeholder id is the tell: a real refinement names the phase-1 row
        // it refines, so a constant placeholder cannot be a real refinement.
        let source = include_str!("correlator.rs");
        let placeholder = [
            "phase1_evidence_id: EvidenceId::from(\"",
            "pending-refinement",
            "\")",
        ]
        .concat();
        assert!(
            !source.contains(&placeholder),
            "a constant placeholder phase-1 id means these are not refinements"
        );
    }

    use super::*;
    use crate::responsibility::signals::SignalGraph;
    use crate::responsibility::types::{
        ActionCandidateType, ActionId, CandidateDerivationMode, IntentAuthoritySource, IntentClass,
        IntentParseState, MessageId, NonLinkReason, NormalizedArg, ProcessId, SignalClass,
    };

    fn pid(id: u32, start: u64) -> ProcessId {
        ProcessId::new(id, start)
    }

    fn msg_id() -> MessageId {
        MessageId::from("msg-test")
    }

    fn make_intent(process_id: ProcessId, tool: &str, args: Vec<NormalizedArg>, ts: u64) -> Intent {
        Intent {
            intent_id: IntentId::new(),
            process_id,
            message_id: msg_id(),
            tool_name: tool.to_string(),
            tool_args: args,
            intent_class: IntentClass::SideEffect,
            parse_state: IntentParseState::Complete,
            primary_matching_eligible: true,
            authority_source: IntentAuthoritySource::SseResponseToolUse,
            timestamp_ns: ts,
            native_tool_call: None,
            declared_conversation_id: None,
        }
    }

    fn make_action(
        process_id: ProcessId,
        action_type: ActionCandidateType,
        args: Vec<NormalizedArg>,
        ts: u64,
    ) -> Action {
        Action {
            outcome: crate::responsibility::types::ActionOutcome::Succeeded,
            syscall_ret: Some(0),
            syscall_name: None,
            action_id: ActionId::new(),
            process_id,
            action_type,
            fd: None,
            normalized_args: args,
            derivation_mode: CandidateDerivationMode::Direct,
            signal_class: SignalClass::HighSignal,
            timestamp_ns: ts,
        }
    }

    fn build_snapshot(
        parent_child_pairs: &[(ProcessId, ProcessId)],
    ) -> (SignalGraph, std::sync::Arc<SignalSnapshot>) {
        let mut g = SignalGraph::new();
        // Add init process
        let init = pid(1, 0);
        for (child, parent) in parent_child_pairs {
            g.observe_exec(
                *child,
                *parent,
                ProcessExecInfo {
                    comm: "test".into(),
                    ..Default::default()
                },
                None,
                child.start_time_ns,
            );
        }
        // Also ensure root is connected
        g.observe_exec(
            init,
            pid(0, 0),
            ProcessExecInfo {
                comm: "init".into(),
                ..Default::default()
            },
            None,
            0,
        );
        let snap = g.snapshot();
        (g, snap)
    }

    #[test]
    fn child_process_action_is_attributed_by_lineage() {
        let agent = pid(900, 1);
        let child = pid(901, 2);
        let (_, snap) = build_snapshot(&[(child, agent)]);

        let mut corr = EvidenceCorrelator::new();
        // The agent types "make build"; the build script (a child process)
        // reads a file whose path appears nowhere in the command.
        let intent = make_intent(
            agent,
            "Bash",
            vec![NormalizedArg::Command("make build".into())],
            1_000,
        );
        assert!(corr.on_intent(intent, &snap).is_empty());

        let action = make_action(
            child,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/tmp/project/secrets.env".into())],
            2_000,
        );
        let results = corr.on_action(action, &snap);
        assert_eq!(results.len(), 1, "lineage must link the child action");
        assert_eq!(results[0].match_level, MatchLevel::ProcessLineage);
        assert_eq!(
            results[0].matched_fields.command.as_deref(),
            Some("make build")
        );
        assert!(results[0].matched_fields.raw_args[0].starts_with("lineage:pid=901"));
    }

    #[test]
    fn lineage_does_not_link_an_unrelated_process_or_a_late_action() {
        let agent = pid(910, 1);
        let child = pid(911, 2);
        let stranger = pid(912, 3);
        let (_, snap) = build_snapshot(&[(child, agent), (stranger, pid(1, 0))]);

        let mut corr = EvidenceCorrelator::new();
        let intent = make_intent(
            agent,
            "Bash",
            vec![NormalizedArg::Command("make build".into())],
            1_000,
        );
        corr.on_intent(intent, &snap);

        // Not a descendant.
        let unrelated = make_action(
            stranger,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/etc/hostname".into())],
            2_000,
        );
        assert!(corr.on_action(unrelated, &snap).is_empty());

        // A descendant, but long after the command finished.
        let late = make_action(
            child,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/etc/hostname".into())],
            999_000_000_000,
        );
        assert!(corr.on_action(late, &snap).is_empty());
    }

    #[test]
    fn test_correlate_same_process_exact_match() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let mut corr = EvidenceCorrelator::new();

        let intent = make_intent(
            p,
            "Write",
            vec![NormalizedArg::Path("/etc/hosts".into())],
            1000,
        );

        // Feed intent first
        let results = corr.on_intent(intent, &snap);
        assert!(results.is_empty()); // No action yet

        let action = make_action(
            p,
            ActionCandidateType::FileWrite,
            vec![NormalizedArg::Path("/etc/hosts".into())],
            2000,
        );

        let results = corr.on_action(action, &snap);
        assert!(!results.is_empty());
        let ev = &results[0];
        assert_eq!(ev.match_level, MatchLevel::L1Exact);
        assert!(ev.confidence > 0.50);
        assert_eq!(
            ev.matched_fields.canonical_path.as_deref(),
            Some("/etc/hosts"),
            "evidence must name the path that linked the pair"
        );
        assert_eq!(ev.matched_fields.raw_args, vec!["/etc/hosts".to_string()]);
    }

    #[test]
    fn test_correlate_action_first_then_intent() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let mut corr = EvidenceCorrelator::new();

        let action = make_action(
            p,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/etc/passwd".into())],
            1000,
        );
        let results = corr.on_action(action, &snap);
        assert!(results.is_empty()); // No intent yet

        let intent = make_intent(
            p,
            "Read",
            vec![NormalizedArg::Path("/etc/passwd".into())],
            2000,
        );
        let results = corr.on_intent(intent, &snap);
        assert!(!results.is_empty());
    }

    #[test]
    fn test_no_correlation_different_files() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let mut corr = EvidenceCorrelator::new();

        let intent = make_intent(
            p,
            "Read",
            vec![NormalizedArg::Path("/etc/hosts".into())],
            1000,
        );
        corr.on_intent(intent, &snap);

        let action = make_action(
            p,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/var/log/syslog".into())],
            2000,
        );
        let results = corr.on_action(action, &snap);
        assert!(results.is_empty());
    }

    #[test]
    fn test_no_correlation_unrelated_processes() {
        let parent = pid(100, 1);
        let child_a = pid(200, 2);
        let child_b = pid(300, 3);

        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            parent,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        snap_g.observe_exec(
            child_a,
            parent,
            ProcessExecInfo {
                comm: "cat".into(),
                ..Default::default()
            },
            None,
            2,
        );
        snap_g.observe_exec(
            child_b,
            parent,
            ProcessExecInfo {
                comm: "cat".into(),
                ..Default::default()
            },
            None,
            3,
        );
        let snap = snap_g.snapshot();

        // Verify tree structure: child_a and child_b are siblings
        assert!(snap.can_correlate(parent, child_a));
        assert!(snap.can_correlate(parent, child_b));

        let mut corr = EvidenceCorrelator::new();

        // Intent from parent, action from child_a → should correlate
        let intent = make_intent(
            parent,
            "Bash",
            vec![NormalizedArg::Command("cat".into())],
            1000,
        );
        let action = make_action(
            child_a,
            ActionCandidateType::ProcessExec,
            vec![NormalizedArg::Command("cat".into())],
            2000,
        );

        let results = corr.on_intent(intent, &snap);
        assert!(results.is_empty());
        let results = corr.on_action(action, &snap);
        assert!(!results.is_empty());
    }

    #[test]
    fn test_dedup_prevents_double_link() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let mut corr = EvidenceCorrelator::new();

        let intent = make_intent(p, "Write", vec![NormalizedArg::Path("/tmp/f".into())], 1000);
        let action = make_action(
            p,
            ActionCandidateType::FileWrite,
            vec![NormalizedArg::Path("/tmp/f".into())],
            2000,
        );

        let results1 = corr.on_intent(intent.clone(), &snap);
        assert!(results1.is_empty());
        let results2 = corr.on_action(action.clone(), &snap);
        assert!(!results2.is_empty());

        // Same intent again should NOT create another link (dedup)
        let results3 = corr.on_intent(intent, &snap);
        assert!(results3.is_empty());
    }

    #[test]
    fn test_drain_diagnostics() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let mut corr = EvidenceCorrelator::new();

        // Intent with no matching action
        let intent = make_intent(
            p,
            "Read",
            vec![NormalizedArg::Path("/etc/shadow".into())],
            1000,
        );
        corr.on_intent(intent, &snap);

        let diags = corr.drain_diagnostics();
        assert!(!diags.is_empty());
        assert_eq!(
            diags[0].reason,
            crate::responsibility::types::NonLinkReason::CandidateNotAvailable
        );

        // Drain should empty
        let diags2 = corr.drain_diagnostics();
        assert!(diags2.is_empty());
    }

    /// Below-cutoff explanations are bounded per intent: the per-pair Cartesian
    /// product used to produce 233k diagnostic rows for one multi-agent run.
    #[test]
    fn below_cutoff_diagnostics_are_bounded_per_intent() {
        let mut corr = EvidenceCorrelator::new();
        let first = IntentId::new();
        let second = IntentId::new();
        let action = ActionId::new();
        let kept: Vec<bool> = (0..(MAX_BELOW_CUTOFF_PER_INTENT + 3))
            .map(|_| corr.record_below_cutoff(&first, &action, 0.1, &MatchLevel::L1Exact, 1))
            .collect();
        assert_eq!(
            kept.iter().filter(|kept| **kept).count(),
            MAX_BELOW_CUTOFF_PER_INTENT as usize
        );
        // A different intent still gets its own bounded set of explanations.
        assert!(corr.record_below_cutoff(&second, &action, 0.1, &MatchLevel::L1Exact, 1));
        assert_eq!(
            corr.drain_diagnostics().len(),
            MAX_BELOW_CUTOFF_PER_INTENT as usize + 1
        );
    }

    /// One action belongs to one intent in the authoritative record. Keeping every
    /// eligible pair made phase-2 evidence quadratic and stalled finalisation.
    #[test]
    fn test_correlate_batch_attributes_an_action_to_one_intent() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();
        let corr = EvidenceCorrelator::new();
        let intents = vec![
            make_intent(
                p,
                "Read",
                vec![NormalizedArg::Path("/etc/hosts".into())],
                1000,
            ),
            make_intent(
                p,
                "Read",
                vec![NormalizedArg::Path("/etc/hosts".into())],
                2000,
            ),
        ];
        let actions = vec![make_action(
            p,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/etc/hosts".into())],
            3000,
        )];
        let result = corr.correlate_batch(&intents, &actions, &snap);
        assert_eq!(result.evidence.len(), 1);
        // No phase-1 comparison exists yet, so nothing is refined (ADR-0101).
        assert!(result.refinements.is_empty());
        // Equal match level: the nearest intent wins, deterministically.
        assert_eq!(result.evidence[0].intent_id, intents[1].intent_id);
    }

    #[test]
    fn test_correlate_batch_no_time_window() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let corr = EvidenceCorrelator::new();

        let intents = vec![make_intent(
            p,
            "Read",
            vec![NormalizedArg::Path("/etc/hosts".into())],
            1000,
        )];
        let actions = vec![
            make_action(
                p,
                ActionCandidateType::FileRead,
                vec![NormalizedArg::Path("/etc/hosts".into())],
                120_000_000_000,
            ), // 120 seconds later — no time gate!
        ];

        let result = corr.correlate_batch(&intents, &actions, &snap);
        // Phase 2 has no time window — should still match
        assert!(!result.evidence.is_empty());
    }

    #[test]
    fn test_correlate_batch_lower_confidence_for_far_apart() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let corr = EvidenceCorrelator::new();

        // Immediate match
        let intents = vec![make_intent(
            p,
            "Read",
            vec![NormalizedArg::Path("/tmp/f".into())],
            1000,
        )];
        let actions = vec![make_action(
            p,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/tmp/f".into())],
            1500,
        )];

        let result_immediate = corr.correlate_batch(&intents, &actions, &snap);

        // Far-apart match (30s)
        let actions_far = vec![make_action(
            p,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/tmp/f".into())],
            30_000_000_000,
        )];

        let result_far = corr.correlate_batch(&intents, &actions_far, &snap);

        // Immediate should have higher confidence than far
        assert!(!result_immediate.evidence.is_empty());
        if !result_far.evidence.is_empty() {
            // Far-apart should still match (no time gate) but with lower confidence
            assert!(result_immediate.evidence[0].confidence >= result_far.evidence[0].confidence);
        }
    }

    /// Round 148 reproduction: a MASleuth write_file intent carries a RELATIVE
    /// path ("output-00.txt") while the FileOpen action carries the ABSOLUTE
    /// path ("/home/lzk/.../workspace/output-00.txt"). L4 basename must link
    /// them (same process, 1ms apart). This pins the correlator's behaviour on
    /// the exact g3-rv3 capture shape.
    #[test]
    fn relative_intent_path_links_to_absolute_action_path() {
        let p = pid(1510867, 1795151734551808528);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "python".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let corr = EvidenceCorrelator::new();
        let intents = vec![make_intent(
            p,
            "Write",
            vec![NormalizedArg::Path("output-00.txt".into())],
            1795151743325667967,
        )];
        let actions = vec![make_action(
            p,
            ActionCandidateType::FileWrite,
            vec![NormalizedArg::Path(
                "/home/lzk/MASleuth/runs/x/workspace/output-00.txt".into(),
            )],
            1795151743326965876,
        )];

        let result = corr.correlate_batch(&intents, &actions, &snap);
        assert!(
            !result.evidence.is_empty(),
            "relative intent path must link to absolute action path via basename"
        );
    }

    #[test]
    fn test_correlate_batch_emits_no_refinements_without_phase1_comparison() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let corr = EvidenceCorrelator::new();

        let intents = vec![make_intent(
            p,
            "Read",
            vec![NormalizedArg::Path("/etc/hosts".into())],
            1000,
        )];
        let actions = vec![make_action(
            p,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/etc/hosts".into())],
            2000,
        )];

        let result = corr.correlate_batch(&intents, &actions, &snap);
        assert_eq!(result.evidence.len(), 1);
        // This correlator does not compare phase 1 with phase 2, so it produces no
        // refinements. It used to emit one `Discovered` row per evidence with a
        // constant placeholder phase-1 id — 30,710 identical rows per run, read by
        // nothing (ADR-0101).
        assert!(result.refinements.is_empty());
    }

    #[test]
    fn test_correlate_batch_non_matching_intents() {
        let p = pid(100, 1);
        let mut snap_g = SignalGraph::new();
        snap_g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = snap_g.snapshot();

        let corr = EvidenceCorrelator::new();

        let intents = vec![make_intent(
            p,
            "Read",
            vec![NormalizedArg::Path("/etc/hosts".into())],
            1000,
        )];
        let actions = vec![make_action(
            p,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/var/log/syslog".into())],
            2000,
        )];

        let result = corr.correlate_batch(&intents, &actions, &snap);
        assert!(result.evidence.is_empty());
        assert!(!result.non_links.is_empty());
    }

    /// Phase 2 is one-to-one per action. The winner is chosen by match level,
    /// then quantized confidence, then inverse time distance, and the first
    /// candidate wins a full tie. Evidence is emitted in the original accepted
    /// candidate order (intent-major), not action-major. Confidence includes the
    /// competing-match count seen before the candidate, so that count must not
    /// change when only the winner is retained.
    #[test]
    fn correlate_batch_winner_ranking_order_and_confidence_are_stable() {
        let agent = pid(700, 1);
        let child = pid(701, 2);
        let (_, snap) = build_snapshot(&[(child, agent)]);
        let corr = EvidenceCorrelator::new();

        let intents = vec![
            make_intent(
                agent,
                "Read",
                vec![NormalizedArg::Path("/data/a".into())],
                1_000,
            ),
            make_intent(
                agent,
                "Read",
                vec![NormalizedArg::Path("/data/a".into())],
                2_000,
            ),
            make_intent(
                child,
                "Read",
                vec![NormalizedArg::Path("/data/a".into())],
                3_000,
            ),
        ];
        let actions = vec![
            make_action(
                agent,
                ActionCandidateType::FileRead,
                vec![NormalizedArg::Path("/data/a".into())],
                1_000,
            ),
            make_action(
                child,
                ActionCandidateType::FileRead,
                vec![NormalizedArg::Path("/data/a".into())],
                2_000,
            ),
            make_action(
                agent,
                ActionCandidateType::FileRead,
                vec![NormalizedArg::Path("/data/a".into())],
                3_000,
            ),
        ];

        let result = corr.correlate_batch(&intents, &actions, &snap);
        assert_eq!(result.evidence.len(), 3);
        assert!(result.non_links.is_empty());

        // action 0: intents 0/1 tie on confidence, the nearer intent (0) wins.
        assert_eq!(result.evidence[0].action_id, actions[0].action_id);
        assert_eq!(result.evidence[0].intent_id, intents[0].intent_id);
        assert!((result.evidence[0].confidence - 0.93).abs() < 1e-6);
        assert_eq!(
            result.evidence[0].matched_fields.canonical_path.as_deref(),
            Some("/data/a")
        );

        // action 2 appears before action 1 because evidence keeps the
        // accepted-candidate order: intent 1's action 2 is accepted before
        // intent 2's action 1. action 2: equal level/confidence, intent 1 is
        // nearer than intent 0. action 1: same-process high confidence wins.
        assert_eq!(result.evidence[1].action_id, actions[2].action_id);
        assert_eq!(result.evidence[1].intent_id, intents[1].intent_id);
        assert!((result.evidence[1].confidence - 0.85).abs() < 1e-6);
        assert_eq!(result.evidence[2].action_id, actions[1].action_id);
        assert_eq!(result.evidence[2].intent_id, intents[2].intent_id);
        assert!((result.evidence[2].confidence - 0.93).abs() < 1e-6);
        // No phase-1 comparison exists yet, so nothing is refined (ADR-0101).
        assert!(result.refinements.is_empty());
    }

    /// Peak resident set (KiB) from /proc, used to bound transient candidate
    /// retention. Only the focused fixture test reads it.
    #[cfg(target_os = "linux")]
    fn peak_rss_kib() -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        status.lines().find_map(|line| {
            let value = line.strip_prefix("VmHWM:")?;
            value.split_whitespace().next()?.parse().ok()
        })
    }

    /// Many intents and actions in distinct process trees. Retaining every
    /// accepted pair makes this fixture clone Cartesian `NormalizedArgs` and
    /// spike RSS; retaining one best candidate per action stays bounded.
    #[test]
    fn correlate_batch_bounds_retained_candidates_for_many_pairs() {
        // VmHWM is process-wide; isolate this budget from parallel unit tests.
        if cfg!(target_os = "linux") && std::env::var_os("MTL_CORRELATOR_MEMORY_CHILD").is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "responsibility::evidence::correlator::tests::correlate_batch_bounds_retained_candidates_for_many_pairs",
                    "--exact",
                    "--test-threads=1",
                ])
                .env("MTL_CORRELATOR_MEMORY_CHILD", "1")
                .output()
                .expect("run isolated memory check");
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        }
        const TREES: usize = 4;
        const INTENTS_PER_TREE: usize = 16;
        const ACTIONS_PER_TREE: usize = 5_000;

        let mut intents = Vec::with_capacity(TREES * INTENTS_PER_TREE);
        let mut actions = Vec::with_capacity(TREES * ACTIONS_PER_TREE);
        for tree in 0..TREES {
            // Each tree is a disconnected single process. Actions in another
            // tree fail can_correlate, while a tree's own intents all match.
            let agent = pid(1_000 + tree as u32 * 10, 1 + tree as u64);
            for _ in 0..INTENTS_PER_TREE {
                intents.push(make_intent(
                    agent,
                    "Read",
                    vec![NormalizedArg::Path("/data/shared".into())],
                    0,
                ));
            }
            for _ in 0..ACTIONS_PER_TREE {
                actions.push(make_action(
                    agent,
                    ActionCandidateType::FileRead,
                    vec![NormalizedArg::Path("/data/shared".into())],
                    0,
                ));
            }
        }
        let (_, snap) = build_snapshot(&[]);
        let corr = EvidenceCorrelator::new();

        #[cfg(target_os = "linux")]
        let before_kib = peak_rss_kib();
        let result = corr.correlate_batch(&intents, &actions, &snap);

        // Each action is attributed to the first intent of its tree: every
        // candidate in a tree has identical level, confidence and time delta,
        // so the first accepted candidate wins. Evidence order is intent-major.
        assert_eq!(result.evidence.len(), TREES * ACTIONS_PER_TREE);
        for tree in 0..TREES {
            let expected = &intents[tree * INTENTS_PER_TREE].intent_id;
            let first = &result.evidence[tree * ACTIONS_PER_TREE];
            let last = &result.evidence[(tree + 1) * ACTIONS_PER_TREE - 1];
            assert_eq!(&first.intent_id, expected);
            assert_eq!(&last.intent_id, expected);
        }

        // L1 + HighSignal = 0.93; each earlier accepted match for the same
        // intent costs 0.04, capped at 0.20.
        for (index, expected) in [(0, 0.93), (1, 0.89), (2, 0.85), (5, 0.73)]
            .into_iter()
            .chain([(ACTIONS_PER_TREE - 1, 0.73)])
        {
            let confidence = result.evidence[index].confidence;
            assert!(
                (confidence - expected).abs() < 1e-5,
                "evidence[{index}] confidence {confidence} != {expected}"
            );
        }

        // Non-first intents stay unlinked and get one explanation each.
        assert_eq!(result.non_links.len(), TREES * (INTENTS_PER_TREE - 1));
        assert!(
            result
                .non_links
                .iter()
                .all(|diag| diag.reason == NonLinkReason::NoArgumentMatch)
        );

        #[cfg(target_os = "linux")]
        if let (Some(before), Some(after)) = (before_kib, peak_rss_kib()) {
            let growth_kib = after.saturating_sub(before);
            assert!(
                growth_kib <= 64 * 1024,
                "correlate_batch grew peak RSS by {growth_kib} KiB for {} accepted pairs",
                TREES * INTENTS_PER_TREE * ACTIONS_PER_TREE
            );
        }
    }

    #[test]
    fn test_compute_tree_distance_same_process() {
        let p = pid(100, 1);
        let mut g = SignalGraph::new();
        g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        let snap = g.snapshot();

        assert_eq!(compute_tree_distance(p, p, &snap), 0);
    }

    #[test]
    fn test_compute_tree_distance_child() {
        let parent = pid(100, 1);
        let child = pid(200, 2);
        let mut g = SignalGraph::new();
        g.observe_exec(
            parent,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        g.observe_exec(
            child,
            parent,
            ProcessExecInfo {
                comm: "cat".into(),
                ..Default::default()
            },
            None,
            2,
        );
        let snap = g.snapshot();

        let d = compute_tree_distance(parent, child, &snap);
        assert_eq!(d, 1);
    }

    #[test]
    fn test_compute_tree_distance_grandchild() {
        let p = pid(100, 1);
        let c1 = pid(200, 2);
        let c2 = pid(300, 3);
        let mut g = SignalGraph::new();
        g.observe_exec(
            p,
            pid(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            1,
        );
        g.observe_exec(
            c1,
            p,
            ProcessExecInfo {
                comm: "bash".into(),
                ..Default::default()
            },
            None,
            2,
        );
        g.observe_exec(
            c2,
            c1,
            ProcessExecInfo {
                comm: "cat".into(),
                ..Default::default()
            },
            None,
            3,
        );
        let snap = g.snapshot();

        let d = compute_tree_distance(p, c2, &snap);
        assert_eq!(d, 2);
    }

    // ── M2b inverted-index equivalence (oracle = pre-M2b full scan) ──

    fn evidence_key(evidence: &CorrelationEvidence) -> serde_json::Value {
        let mut value = serde_json::to_value(evidence).unwrap();
        value.as_object_mut().unwrap().remove("evidence_id");
        value
    }

    fn diagnostic_key(diagnostic: &NonLinkDiagnostic) -> serde_json::Value {
        let mut value = serde_json::to_value(diagnostic).unwrap();
        value.as_object_mut().unwrap().remove("diagnostic_id");
        value
    }

    fn oracle_pair() -> (EvidenceCorrelator, EvidenceCorrelator) {
        let mut oracle = EvidenceCorrelator::with_buffer_config(64, 120_000_000_000);
        oracle.set_oracle_mode(true);
        let indexed = EvidenceCorrelator::with_buffer_config(64, 120_000_000_000);
        (oracle, indexed)
    }

    /// Deterministic differential property test: the indexed path and the
    /// original full-buffer scan must return identical evidence, diagnostics
    /// and correlation counts on the same randomized event stream.
    #[test]
    fn indexed_path_matches_full_scan_oracle_on_randomized_streams() {
        let procs = [
            pid(100, 1),
            pid(101, 2),
            pid(102, 3),
            pid(103, 4),
            pid(104, 5),
        ];
        let paths = [
            "/etc/hosts",
            "/etc/hosts ",
            "./etc/hosts",
            "/tmp/x",
            "/tmp/x/y",
            "~/secrets",
            "/root/secrets",
            "/a",
            "/b/a",
            "/tmp/a",
            "a",
            "a/b",
            "/tmp/",
            "",
            "/var/log/app.log",
        ];
        let commands = [
            "ls",
            "ls -la",
            "make build",
            "python3",
            "/usr/bin/python3",
            "a",
            "",
            "curl https://api.example.com/x",
            "cat /etc/hosts",
        ];
        let urls = [
            ("api.example.com", Some(443)),
            ("API.EXAMPLE.COM", Some(443)),
            ("example.com", None),
            ("a", Some(80)),
            ("", None),
            ("unknown", Some(443)),
        ];

        let mut rng: u64 = 0x5eed_1234_abcd_ef01;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };

        let (mut oracle, mut indexed) = oracle_pair();
        let (graph, root_snapshot) = build_snapshot(&[
            (procs[1], procs[0]),
            (procs[2], procs[1]),
            (procs[3], pid(1, 0)),
            (procs[4], pid(1, 0)),
        ]);
        let _ = &graph;
        let current = root_snapshot;
        for step in 0..240u64 {
            let ts = 1_000_000 + step * 1_000;
            let process = procs[(next() % procs.len() as u64) as usize];
            let make_args = |next: &mut dyn FnMut() -> u64| -> Vec<NormalizedArg> {
                match next() % 6 {
                    0 => vec![NormalizedArg::Path(
                        paths[(next() % paths.len() as u64) as usize].to_string(),
                    )],
                    1 => vec![NormalizedArg::Command(
                        commands[(next() % commands.len() as u64) as usize].to_string(),
                    )],
                    2 => {
                        let (host, port) = urls[(next() % urls.len() as u64) as usize];
                        vec![NormalizedArg::Url {
                            host: host.to_string(),
                            port,
                        }]
                    }
                    3 => vec![
                        NormalizedArg::Path(
                            paths[(next() % paths.len() as u64) as usize].to_string(),
                        ),
                        NormalizedArg::Command(
                            commands[(next() % commands.len() as u64) as usize].to_string(),
                        ),
                    ],
                    4 => vec![NormalizedArg::Content("secret".into())],
                    _ => vec![NormalizedArg::OpenFlags(1)],
                }
            };
            let is_intent = next() % 2 == 0;
            if is_intent {
                let mut intent = make_intent(
                    process,
                    if next() % 2 == 0 { "Read" } else { "Bash" },
                    make_args(&mut next),
                    ts,
                );
                intent.primary_matching_eligible = next() % 7 != 0;
                let left = oracle.on_intent(intent.clone(), &current);
                let right = indexed.on_intent(intent, &current);
                assert_eq!(
                    left.iter().map(evidence_key).collect::<Vec<_>>(),
                    right.iter().map(evidence_key).collect::<Vec<_>>(),
                    "evidence mismatch at step {step}"
                );
            } else {
                let action = make_action(
                    process,
                    ActionCandidateType::FileRead,
                    make_args(&mut next),
                    ts,
                );
                let left = oracle.on_action(action.clone(), &current);
                let right = indexed.on_action(action, &current);
                assert_eq!(
                    left.iter().map(evidence_key).collect::<Vec<_>>(),
                    right.iter().map(evidence_key).collect::<Vec<_>>(),
                    "evidence mismatch at step {step}"
                );
            }
            let left_diag = oracle
                .drain_diagnostics()
                .iter()
                .map(diagnostic_key)
                .collect::<Vec<_>>();
            let right_diag = indexed
                .drain_diagnostics()
                .iter()
                .map(diagnostic_key)
                .collect::<Vec<_>>();
            assert_eq!(left_diag, right_diag, "diagnostics mismatch at step {step}");
            assert_eq!(
                oracle.correlation_count(),
                indexed.correlation_count(),
                "correlation count mismatch at step {step}"
            );
            assert_eq!(oracle.intent_buffer_len(), indexed.intent_buffer_len());
            assert_eq!(oracle.action_buffer_len(), indexed.action_buffer_len());
        }
        let index_json = indexed.index_diagnostics();
        assert_eq!(index_json["schema"], "mtagentlens.correlator-index/v1");
        assert_eq!(
            index_json["intents"]["live_items"],
            indexed.intent_buffer_len() as u64
        );
        assert_eq!(
            index_json["actions"]["live_items"],
            indexed.action_buffer_len() as u64
        );
    }

    /// TTL/size eviction must not leave stale index entries that change
    /// results, and the rebuild path must keep parity with the oracle.
    #[test]
    fn index_eviction_and_rebuild_preserve_scan_semantics() {
        let process = pid(200, 1);
        let (mut graph, root_snapshot) = build_snapshot(&[(process, pid(1, 0))]);
        let mut current = root_snapshot;
        let mut oracle = EvidenceCorrelator::with_buffer_config(8, 50_000);
        oracle.set_oracle_mode(true);
        let mut indexed = EvidenceCorrelator::with_buffer_config(8, 50_000);
        for step in 0..120u64 {
            let ts = 1_000 + step * 1_000;
            let args = vec![NormalizedArg::Path(format!("/tmp/evict-{}.txt", step % 12))];
            if step % 2 == 0 {
                let intent = make_intent(process, "Read", args, ts);
                let left = oracle.on_intent(intent.clone(), &current);
                let right = indexed.on_intent(intent, &current);
                assert_eq!(
                    left.iter().map(evidence_key).collect::<Vec<_>>(),
                    right.iter().map(evidence_key).collect::<Vec<_>>(),
                    "intent mismatch step {step}"
                );
            } else {
                let action = make_action(process, ActionCandidateType::FileRead, args, ts);
                let left = oracle.on_action(action.clone(), &current);
                let right = indexed.on_action(action, &current);
                assert_eq!(
                    left.iter().map(evidence_key).collect::<Vec<_>>(),
                    right.iter().map(evidence_key).collect::<Vec<_>>(),
                    "action mismatch step {step}"
                );
            }
            let left_diag = oracle
                .drain_diagnostics()
                .iter()
                .map(diagnostic_key)
                .collect::<Vec<_>>();
            let right_diag = indexed
                .drain_diagnostics()
                .iter()
                .map(diagnostic_key)
                .collect::<Vec<_>>();
            assert_eq!(left_diag, right_diag, "diagnostics mismatch step {step}");
        }
        assert_eq!(oracle.correlation_count(), indexed.correlation_count());
        let json = indexed.index_diagnostics();
        assert!(json["actions"]["dead_items"].as_u64().unwrap() > 0);
        let _ = &mut graph;
        let _ = &mut current;
    }

    /// Short arguments are outside the 3-gram index; the fallback path must
    /// still reproduce every oracle match and report itself in the counters.
    #[test]
    fn short_argument_fallback_matches_oracle_and_is_counted() {
        let process = pid(300, 1);
        let (_graph, snapshot) = build_snapshot(&[(process, pid(1, 0))]);
        let (mut oracle, mut indexed) = oracle_pair();
        let mut step = 0u64;
        let mut next_ts = || {
            step += 1;
            1_000 + step * 1_000
        };
        // Command "py" (2 chars) is contained in the path basename "py"; this
        // match is only reachable through the fallback bucket.
        let intent = make_intent(
            process,
            "Bash",
            vec![NormalizedArg::Command("py".into())],
            next_ts(),
        );
        assert_eq!(
            oracle
                .on_intent(intent.clone(), &snapshot)
                .iter()
                .map(evidence_key)
                .collect::<Vec<_>>(),
            indexed
                .on_intent(intent, &snapshot)
                .iter()
                .map(evidence_key)
                .collect::<Vec<_>>()
        );
        let action = make_action(
            process,
            ActionCandidateType::FileRead,
            vec![NormalizedArg::Path("/x/py".into())],
            next_ts(),
        );
        let left = oracle.on_action(action.clone(), &snapshot);
        let right = indexed.on_action(action, &snapshot);
        assert_eq!(left.len(), 1, "short-arg fallback must link the pair");
        assert_eq!(
            left.iter().map(evidence_key).collect::<Vec<_>>(),
            right.iter().map(evidence_key).collect::<Vec<_>>()
        );
        let json = indexed.index_diagnostics();
        assert!(
            json["intents"]["fallback_items"].as_u64().unwrap()
                + json["actions"]["fallback_items"].as_u64().unwrap()
                > 0,
            "fallback usage must be visible in diagnostics: {json}"
        );
    }

    // ── M2b benchmark (env-gated: before=oracle scan, after=indexed) ──

    fn bench_mix(mut value: u64) -> u64 {
        value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = value;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn bench_path(session: u64, index: u64) -> String {
        // Short common prefix: 8-gram windows carry 5 random hex chars, so L5
        // collisions stay negligible and the measurement is scan cost.
        // Unique first component + 32 hex chars: realistic per-session
        // workspaces, no shared component prefix or 8-gram between paths.
        let _ = session;
        format!(
            "/w{:016x}/{:016x}{:016x}.bin",
            bench_mix(index ^ 0x1357_9BDF_2468_ACE0),
            bench_mix(index ^ 0xABCD_EF01_2345_6789),
            bench_mix(index.wrapping_mul(0xD1B5_4A32_D192_ED03))
        )
    }

    fn percentile(sorted: &[u64], p: f64) -> u64 {
        if sorted.is_empty() {
            return 0;
        }
        let rank = ((sorted.len() - 1) as f64 * p).round() as usize;
        sorted[rank.min(sorted.len() - 1)]
    }

    fn bench_summary(mut samples: Vec<u64>) -> serde_json::Value {
        samples.sort_unstable();
        serde_json::json!({
            "count": samples.len(),
            "p50_ns": percentile(&samples, 0.50),
            "p95_ns": percentile(&samples, 0.95),
            "p99_ns": percentile(&samples, 0.99),
            "max_ns": *samples.last().unwrap_or(&0),
        })
    }

    fn rss_peak_kb() -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status.lines().find_map(|line| {
                    let rest = line.strip_prefix("VmHWM:")?;
                    rest.split_whitespace().next()?.parse().ok()
                })
            })
            .unwrap_or(0)
    }

    fn run_bench(oracle_mode: bool, events: u64) -> serde_json::Value {
        let (graph, _root_snapshot) = build_snapshot(&[
            (pid(5_010, 2), pid(1, 0)),
            (pid(5_020, 3), pid(1, 0)),
            (pid(5_030, 4), pid(1, 0)),
            (pid(5_040, 5), pid(1, 0)),
            (pid(5_050, 6), pid(1, 0)),
            (pid(5_060, 7), pid(1, 0)),
            (pid(5_070, 8), pid(1, 0)),
            (pid(5_080, 9), pid(1, 0)),
        ]);
        let snapshot = graph.snapshot();
        let mut correlator = EvidenceCorrelator::with_buffer_config(10_000, 120_000_000_000);
        if oracle_mode {
            correlator.set_oracle_mode(true);
        }
        let procs = [
            pid(5_010, 2),
            pid(5_020, 3),
            pid(5_030, 4),
            pid(5_040, 5),
            pid(5_050, 6),
            pid(5_060, 7),
            pid(5_070, 8),
            pid(5_080, 9),
        ];
        let mut samples = Vec::with_capacity(events as usize);
        let started = std::time::Instant::now();
        for index in 0..events {
            let ts = 1_700_000_000_000_000_000 + index * 2_000_000;
            let session = (index / 4_000) % 8;
            let process = procs[session as usize];
            let call = std::time::Instant::now();
            if index % 2 == 0 {
                let intent = make_intent(
                    process,
                    if index % 3 == 0 { "Read" } else { "Write" },
                    vec![NormalizedArg::Path(bench_path(session, index))],
                    ts,
                );
                correlator.on_intent(intent, &snapshot);
            } else {
                let action = make_action(
                    process,
                    ActionCandidateType::FileRead,
                    vec![NormalizedArg::Path(bench_path(session, index - 1))],
                    ts,
                );
                correlator.on_action(action, &snapshot);
            }
            samples.push(call.elapsed().as_nanos() as u64);
        }
        let wall = started.elapsed();
        let summary = bench_summary(samples);
        let rss = rss_peak_kb();
        let index = correlator.index_diagnostics();
        serde_json::json!({
            "events": events,
            "wall_ms": wall.as_secs_f64() * 1_000.0,
            "events_per_sec": events as f64 / wall.as_secs_f64().max(1e-9),
            "latency": summary,
            "correlation_count": correlator.correlation_count(),
            "peak_rss_mb": rss as f64 / 1024.0,
            "index": index,
        })
    }

    #[test]
    fn m2b_correlator_bench() {
        let Ok(raw) = std::env::var("MTL_CORRELATOR_BENCH_EVENTS") else {
            eprintln!("M2B_BENCH_SKIP: set MTL_CORRELATOR_BENCH_EVENTS to run");
            return;
        };
        let events: u64 = raw.trim().parse().expect("events must be an integer");
        assert!(events > 0);
        let before = run_bench(true, events);
        let after = run_bench(false, events);
        println!(
            "M2B_BENCH {}",
            serde_json::json!({
                "schema": "mtagentlens.correlator-m2b-bench/v1",
                "events": events,
                "before_scan": before,
                "after_index": after,
            })
        );
    }

    /// ADR-0040: with the fan-out switch on, one action keeps the top-K
    /// candidate intents instead of only the best one. Default stays 1 so every
    /// existing one-to-one expectation is unchanged.
    #[test]
    fn candidate_fan_out_keeps_top_k_intents_for_one_action() {
        let agent = pid(700, 1);
        let child = pid(701, 2);
        let (_, snap) = build_snapshot(&[(child, agent)]);
        let corr = EvidenceCorrelator::new();
        let intents = vec![
            make_intent(
                agent,
                "Write",
                vec![NormalizedArg::Path("/data/shared.txt".into())],
                1_000,
            ),
            make_intent(
                agent,
                "Write",
                vec![NormalizedArg::Path("/data/shared.txt".into())],
                2_000,
            ),
        ];
        let actions = vec![make_action(
            child,
            ActionCandidateType::FileOpen,
            vec![NormalizedArg::Path("/data/shared.txt".into())],
            3_000,
        )];

        let one = corr.correlate_batch_with_limit(&intents, &actions, &snap, 1);
        assert_eq!(
            one.evidence.len(),
            1,
            "default keeps one candidate per action"
        );

        let two = corr.correlate_batch_with_limit(&intents, &actions, &snap, 2);
        assert_eq!(
            two.evidence.len(),
            2,
            "top-2 must keep both candidate intents"
        );
        let ids: std::collections::HashSet<&str> =
            two.evidence.iter().map(|e| e.intent_id.as_str()).collect();
        assert_eq!(ids.len(), 2);
        assert!(
            two.evidence
                .iter()
                .all(|e| e.action_id == actions[0].action_id)
        );
    }
}
