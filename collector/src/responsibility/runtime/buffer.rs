// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// buffer.rs — Bounded GraphDeltaBuffer (Vec accumulator).
//
// Per spec §15, the runtime's buffer is a minimal accumulator that collects
// nodes, edges, evidence, and timeline entries for batch processing during
// trigger(). Unlike the legacy buffer.rs, this is intentionally simple:
// no compression, no incremental snapshots, no timeline generation here.
//
// ADR-0027 M0 makes the accumulator explicitly **bounded**: every collection
// has a large, env-overridable cap and evicts oldest-first with a recorded
// counter + `ScopeReduced` coverage signal. Normal-path behaviour/order is
// unchanged while under the caps; a run may never grow the buffer without
// bound and may never lose items silently.

use crate::responsibility::types::alert_types::BehaviorTimelineEntry;
use crate::responsibility::types::evidence_types::{Action, CorrelationEvidence, Intent};
use crate::responsibility::types::graph_types::{ResponsibilityEdge, ResponsibilityNode};
use crate::responsibility::types::ids::{ActionId, IntentId};
use serde_json::{Value, json};

// ─── ADR-0027 M0: explicit buffer bounds ─────────────────────────────

/// Default caps. Large enough that every current benchmark and real run stays
/// below them, small enough that a pathological run cannot grow without bound.
/// Override per collection with `MTL_RUNTIME_MAX_BUFFER_<FIELD>`.
pub const DEFAULT_MAX_NODES: usize = 200_000;
pub const DEFAULT_MAX_EDGES: usize = 500_000;
pub const DEFAULT_MAX_INTENTS: usize = 100_000;
pub const DEFAULT_MAX_ACTIONS: usize = 200_000;
pub const DEFAULT_MAX_EVIDENCE: usize = 200_000;
pub const DEFAULT_MAX_TIMELINE: usize = 100_000;
/// Content-signature dedupe set used by `accept_intent_once`. Bounded
/// separately: it is not a delta queue, so on overflow it resets (dedupe scope
/// is reduced) instead of evicting one entry at a time.
pub const DEFAULT_MAX_INTENT_SIGNATURES: usize = 200_000;

/// Explicit per-collection caps. `0` means "unbounded" (defensive only; env
/// parsing rejects zero so an operator cannot silently disable the bound).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferCaps {
    pub nodes: usize,
    pub edges: usize,
    pub intents: usize,
    pub actions: usize,
    pub evidence: usize,
    pub timeline: usize,
    pub intent_signatures: usize,
}

impl Default for BufferCaps {
    fn default() -> Self {
        Self {
            nodes: DEFAULT_MAX_NODES,
            edges: DEFAULT_MAX_EDGES,
            intents: DEFAULT_MAX_INTENTS,
            actions: DEFAULT_MAX_ACTIONS,
            evidence: DEFAULT_MAX_EVIDENCE,
            timeline: DEFAULT_MAX_TIMELINE,
            intent_signatures: DEFAULT_MAX_INTENT_SIGNATURES,
        }
    }
}

impl BufferCaps {
    /// Read explicit caps from the environment (`MTL_RUNTIME_MAX_BUFFER_*`).
    /// A missing, zero or unparsable value keeps the large default: an
    /// operator cannot accidentally turn the bound into "drop everything".
    pub fn from_env() -> Self {
        let default = Self::default();
        Self {
            nodes: env_cap("MTL_RUNTIME_MAX_BUFFER_NODES", default.nodes),
            edges: env_cap("MTL_RUNTIME_MAX_BUFFER_EDGES", default.edges),
            intents: env_cap("MTL_RUNTIME_MAX_BUFFER_INTENTS", default.intents),
            actions: env_cap("MTL_RUNTIME_MAX_BUFFER_ACTIONS", default.actions),
            evidence: env_cap("MTL_RUNTIME_MAX_BUFFER_EVIDENCE", default.evidence),
            timeline: env_cap("MTL_RUNTIME_MAX_BUFFER_TIMELINE", default.timeline),
            intent_signatures: env_cap(
                "MTL_RUNTIME_MAX_BUFFER_INTENT_SIGNATURES",
                default.intent_signatures,
            ),
        }
    }

    pub fn to_json(self) -> Value {
        json!({
            "nodes": self.nodes,
            "edges": self.edges,
            "intents": self.intents,
            "actions": self.actions,
            "evidence": self.evidence,
            "timeline": self.timeline,
            "intent_signatures": self.intent_signatures,
        })
    }
}

fn env_cap(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

/// Cumulative eviction counters for one buffer (one runtime/run). Every count
/// is an exact witness of items removed to honour a cap; nothing is silent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BufferEvictions {
    pub nodes: u64,
    pub edges: u64,
    pub intents: u64,
    pub actions: u64,
    pub evidence: u64,
    pub timeline: u64,
    /// Signature entries discarded when the dedupe set was reset.
    pub intent_signatures: u64,
    /// Number of full resets of the dedupe set (each reset weakens dedupe).
    pub intent_signature_resets: u64,
}

impl BufferEvictions {
    pub fn total(&self) -> u64 {
        self.nodes
            .saturating_add(self.edges)
            .saturating_add(self.intents)
            .saturating_add(self.actions)
            .saturating_add(self.evidence)
            .saturating_add(self.timeline)
            .saturating_add(self.intent_signatures)
    }

    /// True when any cap removed data: this run's scope is reduced and any
    /// attribution built from it must carry `coverage_gap=scope_reduced`.
    pub fn scope_reduced(&self) -> bool {
        self.total() > 0 || self.intent_signature_resets > 0
    }

    pub fn to_json(self) -> Value {
        json!({
            "nodes": self.nodes,
            "edges": self.edges,
            "intents": self.intents,
            "actions": self.actions,
            "evidence": self.evidence,
            "timeline": self.timeline,
            "intent_signatures": self.intent_signatures,
            "intent_signature_resets": self.intent_signature_resets,
            "total": self.total(),
            "scope_reduced": self.scope_reduced(),
        })
    }
}

/// Evict oldest items until `items.len() <= cap`. Eviction is batched (at
/// least `cap/16`) so sustained overflow costs amortised O(n) instead of
/// O(n) per pushed item. Returns the number of removed items.
pub(crate) fn enforce_cap<T>(items: &mut Vec<T>, cap: usize) -> u64 {
    if cap == 0 || items.len() <= cap {
        return 0;
    }
    let excess = items.len() - cap;
    let batch = (cap / 16).max(1);
    let drop_count = excess.max(batch).min(items.len());
    items.drain(..drop_count);
    drop_count as u64
}

// ─── GraphDeltaBuffer ──────────────────────────────────────────────────

/// Thin accumulator for graph deltas, evidence, and timeline entries.
///
/// Accumulates data between trigger() invocations. Each trigger() drains
/// the buffer and processes accumulated items through the full pipeline.
#[derive(Debug, Clone, Default)]
pub struct GraphDeltaBuffer {
    /// Accumulated graph nodes.
    pub nodes: Vec<ResponsibilityNode>,
    /// Accumulated graph edges.
    pub edges: Vec<ResponsibilityEdge>,
    /// Accumulated intents (for graph builder lookups).
    pub intents: Vec<Intent>,
    /// Accumulated actions (for graph builder lookups).
    pub actions: Vec<Action>,
    /// Accumulated correlation evidence.
    pub evidence: Vec<CorrelationEvidence>,
    /// Behavior timeline entries (ordered by time).
    pub timeline: Vec<BehaviorTimelineEntry>,
    /// Content signatures of intents already accepted.
    ///
    /// An LLM request carries the whole conversation history, so every turn
    /// re-yields the tool calls and prompts of all earlier turns. Without
    /// this, the same logical intent is extracted once per subsequent
    /// request, and every downstream artifact (evidence, claims, alerts)
    /// is multiplied along with it.
    seen_intent_signatures: std::collections::HashSet<u64>,
    /// Explicit M0 caps (env-overridable) and cumulative eviction witnesses.
    caps: BufferCaps,
    evictions: BufferEvictions,
}

impl GraphDeltaBuffer {
    /// Create an empty buffer with the large default caps.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an empty buffer with the caps from `MTL_RUNTIME_MAX_BUFFER_*`.
    pub fn from_env() -> Self {
        Self::with_caps(BufferCaps::from_env())
    }

    /// Create an empty buffer with explicit caps.
    pub fn with_caps(caps: BufferCaps) -> Self {
        Self {
            caps,
            ..Self::default()
        }
    }

    pub fn caps(&self) -> BufferCaps {
        self.caps
    }

    pub fn evictions(&self) -> BufferEvictions {
        self.evictions
    }

    /// True when any cap removed data in this buffer's lifetime.
    pub fn scope_reduced(&self) -> bool {
        self.evictions.scope_reduced()
    }

    /// Explicit coverage-gap names for diagnostics/checkpoint consumers.
    pub fn coverage_gaps(&self) -> Vec<&'static str> {
        if self.scope_reduced() {
            vec!["scope_reduced"]
        } else {
            Vec::new()
        }
    }

    /// Current sizes + caps + eviction witnesses. This is the M0 status view
    /// surfaced through `ResponsibilityRuntime::m0_metrics` and the persisted
    /// checkpoint's `capture_quality`.
    pub fn status_json(&self) -> Value {
        json!({
            "caps": self.caps.to_json(),
            "sizes": {
                "nodes": self.nodes.len(),
                "edges": self.edges.len(),
                "intents": self.intents.len(),
                "actions": self.actions.len(),
                "evidence": self.evidence.len(),
                "timeline": self.timeline.len(),
                "intent_signatures": self.seen_intent_signatures.len(),
            },
            "evictions": self.evictions.to_json(),
            "scope_reduced": self.scope_reduced(),
            "coverage_gaps": self.coverage_gaps(),
        })
    }

    /// Push a graph node into the buffer.
    pub fn push_node(&mut self, node: ResponsibilityNode) {
        self.nodes.push(node);
        self.evictions.nodes += enforce_cap(&mut self.nodes, self.caps.nodes);
    }

    /// Push a graph edge into the buffer.
    pub fn push_edge(&mut self, edge: ResponsibilityEdge) {
        self.edges.push(edge);
        self.evictions.edges += enforce_cap(&mut self.edges, self.caps.edges);
    }

    /// Push an intent into the buffer.
    ///
    /// Unconditional: the runtime re-pushes intents after draining them, so
    /// this must not filter. Use [`Self::accept_intent_once`] at the point of
    /// extraction to suppress re-observations of the same content.
    pub fn push_intent(&mut self, intent: Intent) {
        self.intents.push(intent);
        self.evictions.intents += enforce_cap(&mut self.intents, self.caps.intents);
    }

    /// Record an intent's content signature.
    ///
    /// Returns `true` for a new process/context/native-reference/content
    /// combination, `false` for its re-observation. Callers should skip the
    /// intent when this returns `false`. The signature deliberately excludes
    /// timestamp and message id: those differ on every re-extraction, which is
    /// exactly why the existing id-based dedup never fired.
    pub fn accept_intent_once(&mut self, intent: &Intent) -> bool {
        self.enforce_signature_cap();
        self.seen_intent_signatures
            .insert(intent_content_signature(intent))
    }

    /// Reset the dedupe set when it reaches its cap. Resetting (rather than
    /// evicting one entry) keeps the set's memory bound at a cost of allowing
    /// previously-seen content through again; both the eviction and the reset
    /// are counted, so the reduced scope is never silent.
    fn enforce_signature_cap(&mut self) {
        let cap = self.caps.intent_signatures;
        if cap == 0 || self.seen_intent_signatures.len() < cap {
            return;
        }
        self.evictions.intent_signatures += self.seen_intent_signatures.len() as u64;
        self.evictions.intent_signature_resets += 1;
        self.seen_intent_signatures.clear();
    }

    /// A captured response id distinguishes otherwise identical calls when
    /// the protocol supplied no native call id. The stable extraction index
    /// retains identical occurrences within one response. History uses the
    /// original content signature, and native references keep precedence.
    pub(super) fn accept_response_intent_once(
        &mut self,
        intent: &Intent,
        response_id: Option<&str>,
        call_index: usize,
    ) -> bool {
        let Some(response_id) = response_id.filter(|id| !id.trim().is_empty()) else {
            return self.accept_intent_once(intent);
        };
        if intent.native_tool_call.is_some() {
            return self.accept_intent_once(intent);
        }
        self.enforce_signature_cap();
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let signature = intent_content_signature(intent);
        ("observed_response", response_id, call_index, signature).hash(&mut hasher);
        let accepted = self.seen_intent_signatures.insert(hasher.finish());
        // Later request-history copies still use the legacy content key.
        // Register it without using it to erase a distinct response call.
        if accepted {
            self.seen_intent_signatures.insert(signature);
        }
        accepted
    }

    /// Push an action into the buffer.
    pub fn push_action(&mut self, action: Action) {
        self.actions.push(action);
        self.evictions.actions += enforce_cap(&mut self.actions, self.caps.actions);
    }

    /// Push correlation evidence into the buffer.
    pub fn push_evidence(&mut self, ev: CorrelationEvidence) {
        self.evidence.push(ev);
        self.evictions.evidence += enforce_cap(&mut self.evidence, self.caps.evidence);
    }

    /// Push a timeline entry.
    pub fn push_timeline(&mut self, entry: BehaviorTimelineEntry) {
        self.timeline.push(entry);
        self.evictions.timeline += enforce_cap(&mut self.timeline, self.caps.timeline);
    }

    /// Total node count.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Total edge count.
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Total evidence count.
    pub fn evidence_count(&self) -> usize {
        self.evidence.len()
    }

    /// Whether the buffer has any accumulated items.
    pub fn has_pending(&self) -> bool {
        !self.nodes.is_empty()
            || !self.edges.is_empty()
            || !self.evidence.is_empty()
            || !self.timeline.is_empty()
    }

    /// Whether anything a trigger would consume is buffered: graph deltas plus
    /// intents/actions (which drive claims and behavioural scoring even when no
    /// graph edge was produced yet). The M2b trigger gate must use this, not
    /// `has_pending`, or a pending intent/action batch could be skipped.
    pub fn has_any_pending(&self) -> bool {
        self.has_pending() || !self.intents.is_empty() || !self.actions.is_empty()
    }

    /// Look up an intent by its ID.
    pub fn find_intent_by_id(&self, intent_id: &IntentId) -> Option<&Intent> {
        self.intents.iter().find(|i| i.intent_id == *intent_id)
    }

    /// Look up an action by its ID.
    pub fn find_action_by_id(&self, action_id: &ActionId) -> Option<&Action> {
        self.actions.iter().find(|a| a.action_id == *action_id)
    }

    /// Clear all accumulated data. Called after each trigger().
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.edges.clear();
        self.intents.clear();
        self.actions.clear();
        self.evidence.clear();
        self.timeline.clear();
    }
}

/// Stable content signature of an intent.
///
/// Uses the owning process plus the tool name and normalised arguments — the
/// parts that identify *which agent intended to do what*. Timestamps and
/// freshly generated ids are excluded on purpose, but the process identity is
/// not: two agents that run the same `Bash {command:"ls"}` are two distinct
/// intents, and dropping the second would erase one agent's attribution.
fn intent_content_signature(intent: &Intent) -> u64 {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    intent.process_id.pid.hash(&mut hasher);
    intent.process_id.start_time_ns.hash(&mut hasher);
    intent.tool_name.hash(&mut hasher);
    match serde_json::to_string(&intent.tool_args) {
        Ok(serialised) => serialised.hash(&mut hasher),
        Err(_) => intent.tool_args.len().hash(&mut hasher),
    }
    // Captured native references and declared sessions distinguish two
    // genuinely separate observations of the same tool name and arguments.
    // `None` stays a bounded legacy content-only signature: it does not prove
    // one execution, only that the capture offered no distinguishing anchor.
    if let Some(native) = &intent.native_tool_call {
        native.format.hash(&mut hasher);
        native.id.hash(&mut hasher);
    }
    intent.declared_conversation_id.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::responsibility::types::evidence_types::IntentAuthoritySource;
    use crate::responsibility::types::evidence_types::{
        Intent, IntentClass, IntentParseState, NativeToolCallFormat, NativeToolCallRef,
    };
    use crate::responsibility::types::ids::{IntentId, MessageId, ProcessId};

    fn make_intent(tool: &str, ts: u64) -> Intent {
        Intent {
            intent_id: IntentId::new(),
            process_id: ProcessId::new(1, 0),
            message_id: MessageId::new(),
            tool_name: tool.to_string(),
            tool_args: Vec::new(),
            intent_class: IntentClass::SideEffect,
            parse_state: IntentParseState::Complete,
            primary_matching_eligible: true,
            authority_source: IntentAuthoritySource::SseResponseToolUse,
            timestamp_ns: ts,
            native_tool_call: None,
            declared_conversation_id: None,
        }
    }

    #[test]
    fn accept_intent_once_rejects_repeat_of_same_content() {
        let mut buf = GraphDeltaBuffer::new();
        // Same tool name, different ids and timestamps — exactly what
        // re-extracting the request history produces.
        assert!(
            buf.accept_intent_once(&make_intent("exec", 100)),
            "first sight accepted"
        );
        assert!(
            !buf.accept_intent_once(&make_intent("exec", 200)),
            "later sight rejected"
        );
        assert!(
            !buf.accept_intent_once(&make_intent("exec", 300)),
            "still rejected"
        );
    }

    #[test]
    fn accept_intent_once_allows_distinct_content() {
        let mut buf = GraphDeltaBuffer::new();
        assert!(buf.accept_intent_once(&make_intent("exec", 1)));
        assert!(
            buf.accept_intent_once(&make_intent("ls", 1)),
            "different tool is distinct"
        );
    }

    #[test]
    fn observed_responses_keep_repeated_calls_without_native_ids() {
        let mut buffer = GraphDeltaBuffer::new();
        let intent = make_intent("exec", 1);
        assert!(buffer.accept_response_intent_once(&intent, Some("response-1"), 0));
        assert!(
            !buffer.accept_intent_once(&intent),
            "later history must not multiply a response call"
        );
        assert!(!buffer.accept_response_intent_once(&intent, Some("response-1"), 0));
        assert!(buffer.accept_response_intent_once(&intent, Some("response-2"), 0));
        assert!(buffer.accept_response_intent_once(&intent, Some("response-2"), 1));
        assert!(!buffer.accept_response_intent_once(&intent, Some("response-2"), 1));
    }

    #[test]
    fn response_scope_does_not_replace_a_native_call_reference() {
        let mut buffer = GraphDeltaBuffer::new();
        let intent = with_native(make_intent("Bash", 1), "toolu-1");
        assert!(buffer.accept_response_intent_once(&intent, Some("response-1"), 0));
        assert!(!buffer.accept_response_intent_once(&intent, Some("response-2"), 0));
        assert!(!buffer.accept_intent_once(&intent));
    }

    #[test]
    fn missing_response_scope_keeps_legacy_history_deduplication() {
        let mut buffer = GraphDeltaBuffer::new();
        let intent = make_intent("exec", 1);
        assert!(buffer.accept_response_intent_once(&intent, None, 0));
        assert!(!buffer.accept_intent_once(&intent));
    }

    fn with_native(mut intent: Intent, id: &str) -> Intent {
        intent.native_tool_call = Some(NativeToolCallRef {
            format: NativeToolCallFormat::Anthropic,
            id: id.into(),
        });
        intent
    }

    fn with_conversation(mut intent: Intent, id: &str) -> Intent {
        intent.declared_conversation_id = Some(id.into());
        intent
    }

    #[test]
    fn distinct_native_ids_with_identical_arguments_are_both_kept() {
        let mut buf = GraphDeltaBuffer::new();
        assert!(buf.accept_intent_once(&with_native(make_intent("Bash", 1), "toolu_a")));
        assert!(
            buf.accept_intent_once(&with_native(make_intent("Bash", 2), "toolu_b")),
            "a different captured native call is not a repeat"
        );
    }

    #[test]
    fn same_reference_repeat_is_suppressed() {
        let mut buf = GraphDeltaBuffer::new();
        assert!(buf.accept_intent_once(&with_native(make_intent("Bash", 1), "toolu_a")));
        assert!(
            !buf.accept_intent_once(&with_native(make_intent("Bash", 2), "toolu_a")),
            "re-observing the same native reference is a repeat"
        );
    }

    #[test]
    fn distinct_declared_conversations_with_identical_content_are_both_kept() {
        let mut buf = GraphDeltaBuffer::new();
        assert!(buf.accept_intent_once(&with_conversation(make_intent("UserPrompt", 1), "conv-a")));
        assert!(
            buf.accept_intent_once(&with_conversation(make_intent("UserPrompt", 2), "conv-b")),
            "same process and content in another declared session is distinct"
        );
    }

    // ── ADR-0027 M0: explicit caps + eviction witnesses ──────────────────

    #[test]
    fn under_caps_pushes_keep_insertion_order_and_no_eviction() {
        let mut buffer = GraphDeltaBuffer::with_caps(BufferCaps::default());
        for index in 0..32 {
            buffer.push_intent(make_intent(&format!("tool-{index}"), index as u64));
        }
        assert_eq!(buffer.intents.len(), 32);
        for (index, intent) in buffer.intents.iter().enumerate() {
            assert_eq!(intent.tool_name, format!("tool-{index}"));
        }
        assert_eq!(buffer.evictions().total(), 0);
        assert!(!buffer.scope_reduced());
        assert!(buffer.coverage_gaps().is_empty());
    }

    #[test]
    fn over_cap_evicts_oldest_and_records_exact_witnesses() {
        let caps = BufferCaps {
            intents: 2,
            ..BufferCaps::default()
        };
        let mut buffer = GraphDeltaBuffer::with_caps(caps);
        for index in 0..5u64 {
            buffer.push_intent(make_intent(&format!("tool-{index}"), index));
        }
        // Newest two survive; the three oldest were evicted one-at-a-time
        // (batch size for cap=2 is max(cap/16,1)=1).
        assert_eq!(buffer.intents.len(), 2);
        assert_eq!(buffer.evictions().intents, 3);
        let names: Vec<&str> = buffer
            .intents
            .iter()
            .map(|intent| intent.tool_name.as_str())
            .collect();
        assert_eq!(names, vec!["tool-3", "tool-4"]);
        assert!(buffer.scope_reduced());
        assert_eq!(buffer.coverage_gaps(), vec!["scope_reduced"]);

        let status = buffer.status_json();
        assert_eq!(status["caps"]["intents"], 2);
        assert_eq!(status["sizes"]["intents"], 2);
        assert_eq!(status["evictions"]["intents"], 3);
        assert_eq!(status["evictions"]["total"], 3);
        assert_eq!(status["evictions"]["scope_reduced"], true);
        assert_eq!(status["scope_reduced"], true);
        assert_eq!(status["coverage_gaps"][0], "scope_reduced");
        assert_eq!(buffer.caps().intents, 2);
    }

    #[test]
    fn eviction_batches_keep_the_bound_without_losing_newest_items() {
        let mut values: Vec<u32> = (0..1_000).collect();
        let evicted = enforce_cap(&mut values, 100);
        assert_eq!(values.len(), 100);
        assert_eq!(evicted, 900);
        assert_eq!(values.first(), Some(&900));
        assert_eq!(values.last(), Some(&999));

        let mut fits = vec![1_u32, 2, 3];
        assert_eq!(enforce_cap(&mut fits, 100), 0, "under cap is a no-op");
        assert_eq!(fits, vec![1, 2, 3], "order unchanged under the cap");
    }

    #[test]
    fn signature_cap_resets_the_dedupe_scope_and_counts_it() {
        let caps = BufferCaps {
            intent_signatures: 2,
            ..BufferCaps::default()
        };
        let mut buffer = GraphDeltaBuffer::with_caps(caps);
        assert!(buffer.accept_intent_once(&make_intent("exec", 1)));
        assert!(buffer.accept_intent_once(&make_intent("ls", 2)));
        // Third distinct signature hits the cap: the set is reset (scope
        // reduced), counted, and the new signature is still accepted.
        assert!(buffer.accept_intent_once(&make_intent("curl", 3)));
        let evictions = buffer.evictions();
        assert_eq!(evictions.intent_signatures, 2);
        assert_eq!(evictions.intent_signature_resets, 1);
        assert!(buffer.scope_reduced());
        assert!(buffer.coverage_gaps().contains(&"scope_reduced"));
    }
}
