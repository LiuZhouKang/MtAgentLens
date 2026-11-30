// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// SignalSnapshot — immutable point-in-time view of the signal graph.
// Packaged in Arc for shared ownership across async tasks and queries.

use crate::responsibility::types::{MessageId, NativeToolCallObservation, ProcessId, TlsSessionId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

// ─── ProcessMetadata ─────────────────────────────────────────────────

/// Metadata tracked for a single process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessMetadata {
    /// Composite process identity (pid + start_time_ns).
    pub process_id: ProcessId,
    /// Process name (comm).
    pub comm: String,
    /// Process group ID, if known.
    pub pgid: Option<u32>,
    /// Timestamp (monotonic ns) when this process was first observed.
    pub first_seen_ns: u64,
    /// Timestamp (monotonic ns) when this process was last observed.
    pub last_seen_ns: u64,
    /// When the process exited, if it has exited.
    pub exit_time_ns: Option<u64>,
    /// Exit code, if the process has exited.
    pub exit_code: Option<i32>,
    /// Whether the process is still running.
    pub is_alive: bool,
    /// Full command line, from the EXEC event's `full_command`.
    ///
    /// This is the strongest runtime-identity signal for long-lived services:
    /// a systemd unit's process carries its identifying argv, while `comm` is
    /// often useless (Node sets it to "MainThread" for every app).
    pub cmdline: Option<String>,
    /// Executable path, from the EXEC event's `filename`.
    pub exe_path: Option<String>,
    /// Optional unit name from a verified cgroup-object mapping.
    /// Live EXEC leaves this unknown; numeric kernel PIDs cannot safely index procfs.
    pub cgroup_unit: Option<String>,
}

/// Runtime identity data carried by an EXEC event.
///
/// Bundled rather than passed as loose parameters so that adding a future
/// signal does not ripple through every call site again.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcessExecInfo {
    /// Process name (comm) — may be uninformative for Node/Java services.
    pub comm: String,
    /// Full command line.
    pub cmdline: Option<String>,
    /// Executable path.
    pub exe_path: Option<String>,
    /// cgroup unit name.
    pub cgroup_unit: Option<String>,
}

// ─── Orphan types ────────────────────────────────────────────────────

/// A message that arrived before its TLS session was bound to a process.
#[derive(Debug, Clone)]
pub struct OrphanMessage {
    /// The orphaned message ID.
    pub msg_id: MessageId,
    /// The TLS session it belongs to, if known.
    pub tls_session: Option<TlsSessionId>,
    /// Monotonic timestamp when observed.
    pub ts_ns: u64,
}

/// A TLS session that arrived before its owning process was discovered.
#[derive(Debug, Clone)]
pub struct OrphanTls {
    /// The TLS session.
    pub tls_session: TlsSessionId,
    /// The process that is expected to own this session.
    pub process_id: ProcessId,
    /// Monotonic timestamp when observed.
    pub ts_ns: u64,
}

/// A diagnostic record for when a TLS session is claimed by multiple processes.
#[derive(Debug, Clone)]
pub struct TlsCollision {
    /// The contested TLS session.
    pub tls_session: TlsSessionId,
    /// First process that claimed it.
    pub process_a: ProcessId,
    /// Second process that also claimed it.
    pub process_b: ProcessId,
}

/// A request-declared conversation anchor bound to the observed process and
/// message that carried it.
///
/// The declaration is captured from the LLM request body; it is not
/// authenticated identity. The row keeps the message's observed process
/// association so a shared process can be split for messages only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageConversationBinding {
    pub process_id: ProcessId,
    pub message_id: MessageId,
    pub conversation_id: String,
}

// ─── SignalMetrics ───────────────────────────────────────────────────

/// Aggregate metrics for a signal snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalMetrics {
    /// Total processes tracked.
    pub process_count: usize,
    /// Total TLS sessions bound.
    pub tls_session_count: usize,
    /// Total messages observed (deduplicated across paths).
    pub message_count: usize,
    /// Total orphaned events (messages + TLS).
    pub orphan_count: usize,
    /// Cumulative lost events from eBPF ring buffer overflows.
    pub lost_event_count: u64,
    /// Cumulative map entries walked by `SignalGraph::enforce_tls_bound`.
    ///
    /// Exposed so the TLS bookkeeping cost can be asserted as *work* rather than
    /// as throughput. Throughput measured 178k-209k ev/s over five identical
    /// runs (17% spread), which is too noisy for a gate; this counter is exact
    /// and a regression to per-event rescans makes it grow with the live-session
    /// count.
    #[serde(default)]
    pub tls_bound_probes: u64,
}

// ─── SignalSnapshot ──────────────────────────────────────────────────

/// Immutable point-in-time snapshot of the signal graph.
///
/// All query methods are read-only. The snapshot is cheap to clone
/// (Arc ref-count) and safe to share across threads.
#[derive(Debug, Clone, PartialEq)]
pub struct SignalSnapshot {
    /// All known processes, ordered by `(pid, start_time_ns)`.
    ///
    /// `ProcessId`'s natural order makes the pid index implicit: resolving a
    /// bare pid to its newest incarnation is a range query instead of a scan
    /// over every tracked process. A parallel `pid → start_times` map would
    /// need maintenance on every insert/remove and could drift; this cannot.
    pub(crate) processes: BTreeMap<ProcessId, ProcessMetadata>,
    /// Child → parent edges.
    pub(crate) parent_map: HashMap<ProcessId, ProcessId>,
    /// Parent → children reverse index.
    pub(crate) child_map: HashMap<ProcessId, Vec<ProcessId>>,
    /// TLS session → owning process.
    pub(crate) tls_to_process: HashMap<TlsSessionId, ProcessId>,
    /// TLS session → every process observed on that session (append-only).
    pub(crate) tls_participants: HashMap<TlsSessionId, Vec<ProcessId>>,
    /// Process → currently owned TLS sessions. Reverse index of
    /// `tls_to_process`; without it every per-process lookup scanned all TLS
    /// sessions (O(sessions) per action, quadratic on long mixed runs).
    pub(crate) process_to_tls_sessions: HashMap<ProcessId, Vec<TlsSessionId>>,
    /// TLS session → messages.
    pub(crate) tls_to_messages: HashMap<TlsSessionId, Vec<MessageId>>,
    /// Conversation/session id → processes that carried it (third signal).
    pub(crate) conversation_to_processes: HashMap<String, Vec<ProcessId>>,
    /// Process → conversation ids it carried.
    pub(crate) process_to_conversations: HashMap<ProcessId, Vec<String>>,
    /// Process → directly observed messages.
    pub(crate) direct_process_messages: HashMap<ProcessId, Vec<MessageId>>,
    /// Request-declared message → conversation anchors (unauthenticated).
    pub(crate) message_conversation_bindings: Vec<MessageConversationBinding>,
    /// Structured native tool-call references observed before intent dedup.
    pub(crate) native_tool_call_observations: Vec<NativeToolCallObservation>,
    /// Thread ID → owning process.
    pub(crate) thread_to_process: HashMap<u32, ProcessId>,
    /// Channel → every process observed on that channel (append-only).
    ///
    /// This is the transport-general counterpart of `tls_participants`: a Unix
    /// stream socket, a loopback HTTP connection and a stdio pipe are channels
    /// in exactly the same sense TLS is (ADR-0046). Identity resolution seeds
    /// from this map, so an agent that never opens TLS still gets a component
    /// from the channel it actually uses.
    pub(crate) channel_participants:
        HashMap<crate::responsibility::types::ChannelId, Vec<ProcessId>>,
    /// Process → the agent component it was resolved into.
    ///
    /// This is the *identity* answer (union-find over boundary/delegation/
    /// conversation evidence), not a tree walk. It is what makes correlation
    /// transport- and direction-independent: two processes in one component are
    /// one actor, so an intent proposed by a child and an action executed by its
    /// parent still belong together (measured 2026-11-23: without this, every
    /// real agent action was rejected and the graph was never built).
    pub(crate) process_to_agents: HashMap<ProcessId, crate::responsibility::types::AgentId>,
    /// Pre-computed metrics.
    pub(crate) metrics: SignalMetrics,
}

/// Maximum traversal depth for `is_descendant_or_same` to prevent
/// infinite loops on cyclic graphs.
const MAX_DESCENDANT_DEPTH: usize = 256;

impl SignalSnapshot {
    // ── Process lookups ────────────────────────────────────────────

    /// Look up process metadata by raw pid and start_time_ns.
    pub fn get_process(&self, pid: u32, start_time_ns: u64) -> Option<&ProcessMetadata> {
        self.processes.get(&ProcessId::new(pid, start_time_ns))
    }

    /// Newest known incarnation of a bare pid.
    ///
    /// Event sources that do not carry a start time (HTTP, file and network
    /// layers) report `start_time_ns == 0`. Resolving them must not scan the
    /// process table: a long run holds up to `MAX_PROCESSES` entries and every
    /// such event would pay O(processes). Sorted keys give the newest
    /// incarnation in O(log n) and make PID reuse deterministic.
    pub fn latest_process_id(&self, pid: u32) -> Option<ProcessId> {
        self.processes
            .range(ProcessId::new(pid, 0)..=ProcessId::new(pid, u64::MAX))
            .next_back()
            .map(|(process_id, _)| *process_id)
    }

    /// Number of distinct incarnations recorded for a bare `pid`.
    ///
    /// A timestamp-free event identifies an instance only when this is 0 or 1.
    /// Above that the pid was reused and no generation can be proven from the
    /// event alone, so callers must keep the unresolved id.
    pub fn pid_generation_count(&self, pid: u32) -> usize {
        self.processes
            .range(ProcessId::new(pid, 0)..=ProcessId::new(pid, u64::MAX))
            .count()
    }

    /// Newest incarnation of `pid` that had already started by `at_ns`.
    /// This is the time-aware counterpart of [`Self::latest_process_id`]. A
    /// bare-pid event carries no start time, so resolving it to the *newest*
    /// incarnation is wrong whenever the pid was reused: an event observed
    /// before the later generation started would borrow an identity that did
    /// not exist yet. The ChatGPT audit names this "no proven generation"
    /// (prior release §1 "PID reuse").
    ///
    /// Returns `None` when the pid had no incarnation yet at `at_ns` — the
    /// caller must then keep the unresolved id rather than invent a future
    /// owner.
    pub fn process_id_alive_at(&self, pid: u32, at_ns: u64) -> Option<ProcessId> {
        self.processes
            .range(ProcessId::new(pid, 0)..=ProcessId::new(pid, at_ns))
            .next_back()
            .map(|(process_id, _)| *process_id)
    }

    /// Get the parent of a process.
    pub fn get_parent(&self, process_id: ProcessId) -> Option<ProcessId> {
        self.parent_map.get(&process_id).copied()
    }

    /// Get the children of a process.
    pub fn get_children(&self, process_id: ProcessId) -> &[ProcessId] {
        self.child_map
            .get(&process_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    // ── Correlation queries ────────────────────────────────────────

    /// Whether an intent process can be responsible for an action process.
    ///
    /// Two independent witnesses make two processes the same actor:
    ///
    /// 1. **Agent component** — both were resolved into the same agent by the
    ///    identity layer. This is direction- and transport-independent, and it is
    ///    the primary answer: a tool worker, a sandbox helper or a parent process
    ///    inside the agent's component executes on the agent's behalf.
    /// 2. **Process tree** — the action is a descendant of (or the same as) the
    ///    intent process. Kept for captures where identity has not been resolved
    ///    yet (streaming phase 1) and for processes the identity layer left
    ///    unresolved.
    ///
    /// The component check must come first: measured 2026-11-23, MASleuth's
    /// intent child (pid 279688) and the executing parent (pid 279682) are one
    /// agent, but the tree walk only accepts "action is a descendant of intent",
    /// so every real action was rejected and correlation produced zero edges.
    pub fn can_correlate(&self, intent: ProcessId, action: ProcessId) -> bool {
        // Two resolved identities decide the answer outright. Falling back to
        // the process tree here treated a *different agent* running in the
        // same tree as the intent's own work: one `Bash` intent in a real
        // multi-agent capture absorbed 27,721 actions performed by the child
        // agent it had spawned. A known agent boundary must not be crossed by
        // process causality — the child is a separate actor with its own
        // intents, so its actions are not evidence for the parent's command.
        if let (Some(intent_agent), Some(action_agent)) = (
            self.process_to_agents.get(&intent),
            self.process_to_agents.get(&action),
        ) {
            return intent_agent == action_agent;
        }
        // Unknown attribution on at least one side: the tree is the only
        // evidence left, and a descendant action is the strongest available
        // link (this is how a hook hidden inside a build is caught).
        self.is_descendant_or_same(action, intent)
    }

    /// Whether `process_id` is equal to `ancestor` or a descendant of it.
    ///
    /// Traversal is bounded to `MAX_DESCENDANT_DEPTH` (256) and detects
    /// cycles to prevent infinite loops.
    ///
    /// A missing parent edge stops the walk with `false`. It is never repaired
    /// by scanning `parent_map` for a pid that happens to appear as some other
    /// child's parent: that "global existence" fallback answered the ancestor
    /// question from *another* tree's parent pointers and turned "we did not
    /// observe the parent" into a positive descendant claim (the ChatGPT audit's
    /// §1 "unproven ancestry" defect). Unknown evidence must stay unknown.
    pub fn is_descendant_or_same(&self, process_id: ProcessId, ancestor: ProcessId) -> bool {
        if process_id == ancestor {
            return true;
        }

        let mut visited = HashSet::new();
        let mut current = process_id;
        visited.insert(current);

        for _depth in 0..MAX_DESCENDANT_DEPTH {
            let Some(&parent) = self.parent_map.get(&current) else {
                // Parent EXEC was missed (BPF probe startup window). The chain
                // is broken here, so ancestry is UNPROVEN — not false-negative
                // evidence, and certainly not a positive. Abstain.
                return false;
            };

            // Cycle detection (before ancestor match, to catch corrupted chains)
            if !visited.insert(parent) {
                return false;
            }

            if parent == ancestor {
                return true;
            }

            current = parent;
        }

        // Exceeded max depth — not a descendant within the search limit
        false
    }

    /// Whether a process belongs to an agent's process tree.
    ///
    /// Uses a dual signal to avoid timing-dependent detection:
    /// 1. TLS-based: the process (or ancestor) has TLS sessions (reliable but late)
    /// 2. Comm-based: the process (or ancestor) has a known agent comm
    ///    (available immediately after EXEC, before TLS is established)
    ///
    /// Both signals independently indicate agent ownership. Tool-child
    /// processes (bash, git, etc.) are covered via ancestor traversal.
    pub fn has_agent_ancestry(&self, process_id: ProcessId) -> bool {
        use crate::responsibility::identity::union_find::{
            has_identity_boundary, is_agent_comm, is_agent_exe,
        };

        // With an explicit executable-path boundary, TLS alone must not
        // qualify a process: every Node app runs as `MainThread` and can open
        // TLS.
        let strict = has_identity_boundary();
        let is_agent = |pid: ProcessId| -> bool {
            if !strict && !self.tls_sessions_for_process(pid).is_empty() {
                return true;
            }
            let Some(meta) = self.get_process(pid.pid, pid.start_time_ns) else {
                return false;
            };
            if is_agent_comm(&meta.comm) {
                return true;
            }
            if meta.exe_path.as_deref().is_some_and(is_agent_exe)
                || meta.cmdline.as_deref().is_some_and(is_agent_exe)
            {
                return true;
            }
            false
        };

        if is_agent(process_id) {
            return true;
        }

        let mut visited = HashSet::new();
        let mut current = process_id;
        visited.insert(current);

        for _depth in 0..MAX_DESCENDANT_DEPTH {
            let parent = match self.parent_map.get(&current) {
                Some(&p) => p,
                None => {
                    // Parent EXEC event was missed (e.g. BPF probe startup
                    // window). A process appearing as some other child's parent
                    // does not prove that it is an agent, and it certainly does
                    // not prove a path from this process to an agent: the old
                    // `parent_map.values()` scan answered the ancestry question
                    // from *another* tree's parent pointers. Only a positively
                    // identified process on this chain can establish agent
                    // ancestry; otherwise ownership stays unresolved.
                    return false;
                }
            };

            if !visited.insert(parent) {
                return false;
            }

            if is_agent(parent) {
                return true;
            }

            current = parent;
        }

        false
    }

    // ── TLS queries ────────────────────────────────────────────────

    /// All TLS sessions observed for a given process.
    /// Conversation/session ids carried by a process.
    pub fn conversations_for_process(&self, process_id: ProcessId) -> &[String] {
        self.process_to_conversations
            .get(&process_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Processes that carried a conversation id.
    pub fn processes_for_conversation(&self, conversation_id: &str) -> &[ProcessId] {
        self.conversation_to_processes
            .get(conversation_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// All observed conversation ids.
    pub fn conversation_ids(&self) -> impl Iterator<Item = &String> {
        self.conversation_to_processes.keys()
    }

    /// TLS sessions owned by a process, in observation order.
    ///
    /// Borrows the reverse index instead of cloning it: this runs on the
    /// per-event route path (identity resolution, agent ancestry), so cloning
    /// a process's whole session list turned every event into O(sessions)
    /// allocation and made long mixed runs quadratic. The reverse index is part
    /// of the snapshot invariant: `SignalGraph::observe_tls` and
    /// `RawIdentityInput::to_snapshot` both maintain it, so a snapshot row that
    /// is absent means no session is recorded for that process.
    pub fn tls_sessions_for_process(&self, process_id: ProcessId) -> &[TlsSessionId] {
        self.process_to_tls_sessions
            .get(&process_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// The process that owns a given TLS session.
    pub fn process_for_tls(&self, tls_session: &TlsSessionId) -> Option<ProcessId> {
        self.tls_to_process.get(tls_session).copied()
    }

    /// Whether `process_id` was observed as a participant of `tls_session`.
    ///
    /// `tls_to_process` is a last-writer index: a shared TLS socket has several
    /// observed participants while only the newest one is recorded as owner.
    /// Asking that index "did this process use this session" answers `false`
    /// for every earlier participant and silently drops their evidence from
    /// identity resolution and boundary checks.
    pub fn is_tls_participant(&self, tls_session: &TlsSessionId, process_id: ProcessId) -> bool {
        self.tls_participants
            .get(tls_session)
            .is_some_and(|participants| participants.contains(&process_id))
    }

    /// Every TLS session `process_id` was observed on, owner or not.
    ///
    /// The owner-borrowing [`Self::tls_sessions_for_process`] stays the hot-path
    /// query. This one allocates and is for callers that must not lose an
    /// earlier participant's evidence.
    pub fn tls_sessions_participated_by(&self, process_id: ProcessId) -> Vec<TlsSessionId> {
        let mut sessions: Vec<TlsSessionId> = self
            .tls_participants
            .iter()
            .filter(|(_, participants)| participants.contains(&process_id))
            .map(|(session, _)| session.clone())
            .collect();
        sessions.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        sessions
    }

    // ── Message queries ────────────────────────────────────────────

    /// All messages associated with a process.
    ///
    /// Merges messages from both TLS-path and direct-path bindings.
    /// Results are deduplicated.
    pub fn messages_for_process(&self, process_id: ProcessId) -> Vec<MessageId> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut result = Vec::new();

        // 1. Messages from TLS sessions this process is the *only* participant of.
        //
        // `tls_to_process` keeps a last-writer owner for compatibility, but that
        // owner is not per-message provenance: two processes can share one TLS
        // socket and each emit directly observed messages. Projecting every
        // session message onto the current owner handed the first process's
        // message to the second. A shared session therefore contributes nothing
        // here; the direct process binding below stays the captured fact.
        for tls_session in self.tls_sessions_for_process(process_id) {
            let unique_owner = self
                .tls_participants
                .get(tls_session)
                .is_none_or(|participants| {
                    participants.len() == 1 && participants[0] == process_id
                });
            if !unique_owner {
                continue;
            }
            if let Some(msgs) = self.tls_to_messages.get(tls_session) {
                for m in msgs {
                    if seen.insert(m.as_str()) {
                        result.push(m.clone());
                    }
                }
            }
        }

        // 2. Direct process messages
        if let Some(msgs) = self.direct_process_messages.get(&process_id) {
            for m in msgs {
                if seen.insert(m.as_str()) {
                    result.push(m.clone());
                }
            }
        }

        result
    }

    /// All request-declared message → conversation anchors.
    pub fn message_conversations(&self) -> &[MessageConversationBinding] {
        &self.message_conversation_bindings
    }

    /// Structured native tool-call references frozen at PRE-resolver time.
    pub fn native_tool_call_observations(&self) -> &[NativeToolCallObservation] {
        &self.native_tool_call_observations
    }

    // ── Thread queries ─────────────────────────────────────────────

    /// The process that owns a given thread (by tid).
    pub fn process_for_thread(&self, tid: u32) -> Option<ProcessId> {
        self.thread_to_process.get(&tid).copied()
    }

    // ── Metrics ────────────────────────────────────────────────────

    /// Aggregate metrics for this snapshot.
    pub fn metrics(&self) -> SignalMetrics {
        self.metrics.clone()
    }

    /// Sizes of every per-session/per-process map that has no eviction.
    ///
    /// These are the holders a memory investigation needs to see: each one is
    /// keyed by something that grows with distinct sessions or messages, and
    /// none of them is reported by `metrics()`. Exposing the sizes is what turns
    /// "memory grows" into "this map grows".
    pub fn unbounded_map_sizes(&self) -> serde_json::Value {
        serde_json::json!({
            "processes": self.processes.len(),
            "parent_map": self.parent_map.len(),
            "child_map": self.child_map.len(),
            "tls_to_process": self.tls_to_process.len(),
            "tls_participants": self.tls_participants.len(),
            "process_to_tls_sessions": self.process_to_tls_sessions.len(),
            "tls_to_messages": self.tls_to_messages.len(),
            "conversation_to_processes": self.conversation_to_processes.len(),
            "process_to_conversations": self.process_to_conversations.len(),
            "direct_process_messages": self.direct_process_messages.len(),
            "message_conversation_bindings": self.message_conversation_bindings.len(),
            "native_tool_call_observations": self.native_tool_call_observations.len(),
            "thread_to_process": self.thread_to_process.len(),
        })
    }
}

// ─── Tests ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn pid(id: u32, start: u64) -> ProcessId {
        ProcessId::new(id, start)
    }

    fn process_metadata(id: ProcessId) -> ProcessMetadata {
        ProcessMetadata {
            process_id: id,
            comm: "claude".into(),
            pgid: None,
            first_seen_ns: id.start_time_ns,
            last_seen_ns: id.start_time_ns,
            exit_time_ns: None,
            exit_code: None,
            is_alive: true,
            cmdline: None,
            exe_path: None,
            cgroup_unit: None,
        }
    }

    fn empty_snapshot() -> SignalSnapshot {
        SignalSnapshot {
            processes: BTreeMap::new(),
            parent_map: HashMap::new(),
            child_map: HashMap::new(),
            tls_to_process: HashMap::new(),
            tls_participants: HashMap::new(),
            process_to_tls_sessions: HashMap::new(),
            tls_to_messages: HashMap::new(),
            conversation_to_processes: HashMap::new(),
            process_to_conversations: HashMap::new(),
            direct_process_messages: HashMap::new(),
            message_conversation_bindings: Vec::new(),
            native_tool_call_observations: Vec::new(),
            thread_to_process: HashMap::new(),
            channel_participants: HashMap::new(),
            process_to_agents: HashMap::new(),
            metrics: SignalMetrics {
                process_count: 0,
                tls_session_count: 0,
                tls_bound_probes: 0,
                message_count: 0,
                orphan_count: 0,
                lost_event_count: 0,
            },
        }
    }

    #[test]
    fn latest_process_id_picks_newest_incarnation_of_that_pid_only() {
        let mut processes = BTreeMap::new();
        for id in [pid(42, 100), pid(42, 300), pid(43, 500)] {
            processes.insert(id, process_metadata(id));
        }
        let snap = SignalSnapshot {
            processes,
            ..empty_snapshot()
        };

        assert_eq!(snap.latest_process_id(42), Some(pid(42, 300)));
        assert_eq!(snap.latest_process_id(43), Some(pid(43, 500)));
        assert_eq!(snap.latest_process_id(44), None);
    }

    #[test]
    fn test_get_process_not_found() {
        let snap = SignalSnapshot {
            processes: BTreeMap::new(),
            parent_map: HashMap::new(),
            child_map: HashMap::new(),
            tls_to_process: HashMap::new(),
            tls_participants: HashMap::new(),
            process_to_tls_sessions: HashMap::new(),
            tls_to_messages: HashMap::new(),
            conversation_to_processes: HashMap::new(),
            process_to_conversations: HashMap::new(),
            direct_process_messages: HashMap::new(),
            message_conversation_bindings: Vec::new(),
            native_tool_call_observations: Vec::new(),
            thread_to_process: HashMap::new(),
            channel_participants: HashMap::new(),
            process_to_agents: HashMap::new(),
            metrics: SignalMetrics {
                process_count: 0,
                tls_session_count: 0,
                tls_bound_probes: 0,
                message_count: 0,
                orphan_count: 0,
                lost_event_count: 0,
            },
        };
        assert_eq!(snap.get_process(42, 100), None);
    }

    #[test]
    fn test_get_children_empty_for_unknown() {
        let snap = SignalSnapshot {
            processes: BTreeMap::new(),
            parent_map: HashMap::new(),
            child_map: HashMap::new(),
            tls_to_process: HashMap::new(),
            tls_participants: HashMap::new(),
            process_to_tls_sessions: HashMap::new(),
            tls_to_messages: HashMap::new(),
            conversation_to_processes: HashMap::new(),
            process_to_conversations: HashMap::new(),
            direct_process_messages: HashMap::new(),
            message_conversation_bindings: Vec::new(),
            native_tool_call_observations: Vec::new(),
            thread_to_process: HashMap::new(),
            channel_participants: HashMap::new(),
            process_to_agents: HashMap::new(),
            metrics: SignalMetrics {
                process_count: 0,
                tls_session_count: 0,
                tls_bound_probes: 0,
                message_count: 0,
                orphan_count: 0,
                lost_event_count: 0,
            },
        };
        assert!(snap.get_children(pid(1, 0)).is_empty());
    }

    #[test]
    fn test_is_descendant_or_same_same_process() {
        let mut parent_map = HashMap::new();
        parent_map.insert(pid(2, 1), pid(1, 0));
        let snap = SignalSnapshot {
            processes: BTreeMap::new(),
            parent_map,
            child_map: HashMap::new(),
            tls_to_process: HashMap::new(),
            tls_participants: HashMap::new(),
            process_to_tls_sessions: HashMap::new(),
            tls_to_messages: HashMap::new(),
            conversation_to_processes: HashMap::new(),
            process_to_conversations: HashMap::new(),
            direct_process_messages: HashMap::new(),
            message_conversation_bindings: Vec::new(),
            native_tool_call_observations: Vec::new(),
            thread_to_process: HashMap::new(),
            channel_participants: HashMap::new(),
            process_to_agents: HashMap::new(),
            metrics: SignalMetrics {
                process_count: 0,
                tls_session_count: 0,
                tls_bound_probes: 0,
                message_count: 0,
                orphan_count: 0,
                lost_event_count: 0,
            },
        };
        assert!(snap.is_descendant_or_same(pid(2, 1), pid(1, 0)));
        assert!(snap.is_descendant_or_same(pid(1, 0), pid(1, 0)));
    }

    #[test]
    fn test_is_descendant_or_same_unrelated() {
        let snap = SignalSnapshot {
            processes: BTreeMap::new(),
            parent_map: HashMap::new(),
            child_map: HashMap::new(),
            tls_to_process: HashMap::new(),
            tls_participants: HashMap::new(),
            process_to_tls_sessions: HashMap::new(),
            tls_to_messages: HashMap::new(),
            conversation_to_processes: HashMap::new(),
            process_to_conversations: HashMap::new(),
            direct_process_messages: HashMap::new(),
            message_conversation_bindings: Vec::new(),
            native_tool_call_observations: Vec::new(),
            thread_to_process: HashMap::new(),
            channel_participants: HashMap::new(),
            process_to_agents: HashMap::new(),
            metrics: SignalMetrics {
                process_count: 0,
                tls_session_count: 0,
                tls_bound_probes: 0,
                message_count: 0,
                orphan_count: 0,
                lost_event_count: 0,
            },
        };
        assert!(!snap.is_descendant_or_same(pid(2, 1), pid(1, 0)));
    }

    #[test]
    fn test_cycle_detection() {
        // a → b → c → b  (cycle)
        let mut parent_map = HashMap::new();
        parent_map.insert(pid(2, 2), pid(1, 1)); // b → a
        parent_map.insert(pid(3, 3), pid(2, 2)); // c → b
        parent_map.insert(pid(2, 2), pid(3, 3)); // b → c (cycle)
        let snap = SignalSnapshot {
            processes: BTreeMap::new(),
            parent_map,
            child_map: HashMap::new(),
            tls_to_process: HashMap::new(),
            tls_participants: HashMap::new(),
            process_to_tls_sessions: HashMap::new(),
            tls_to_messages: HashMap::new(),
            conversation_to_processes: HashMap::new(),
            process_to_conversations: HashMap::new(),
            direct_process_messages: HashMap::new(),
            message_conversation_bindings: Vec::new(),
            native_tool_call_observations: Vec::new(),
            thread_to_process: HashMap::new(),
            channel_participants: HashMap::new(),
            process_to_agents: HashMap::new(),
            metrics: SignalMetrics {
                process_count: 0,
                tls_session_count: 0,
                tls_bound_probes: 0,
                message_count: 0,
                orphan_count: 0,
                lost_event_count: 0,
            },
        };
        // Cycle should be detected, return false
        assert!(!snap.is_descendant_or_same(pid(3, 3), pid(1, 1)));
    }
}

#[cfg(test)]
mod ancestry_gap_tests {
    //! Regression tests for the review's "unproven ancestry" defect.
    //!
    //! The ChatGPT audit of the prior release (`350efaeb`, §1 "Unproven
    //! ancestry") found that a missing parent EXEC edge must NOT be repaired by
    //! a global existence scan: that stitches unrelated process trees together
    //! and turns "we did not observe the parent" into "the ancestor holds".
    //!
    //! `is_descendant_or_same` still had that scan (a value-search over the
    //! whole `parent_map`). These tests pin the honest behaviour: without an
    //! observed parent edge the traversal stops and the answer is `false`
    //! (unknown, never a positive).

    use super::*;
    use std::collections::{BTreeMap, HashMap};

    fn pid(id: u32, start: u64) -> ProcessId {
        ProcessId::new(id, start)
    }

    fn snapshot_with(parent_map: HashMap<ProcessId, ProcessId>) -> SignalSnapshot {
        SignalSnapshot {
            processes: BTreeMap::new(),
            parent_map,
            child_map: HashMap::new(),
            tls_to_process: HashMap::new(),
            tls_participants: HashMap::new(),
            process_to_tls_sessions: HashMap::new(),
            tls_to_messages: HashMap::new(),
            conversation_to_processes: HashMap::new(),
            process_to_conversations: HashMap::new(),
            direct_process_messages: HashMap::new(),
            message_conversation_bindings: Vec::new(),
            native_tool_call_observations: Vec::new(),
            thread_to_process: HashMap::new(),
            channel_participants: HashMap::new(),
            process_to_agents: HashMap::new(),
            metrics: SignalMetrics {
                process_count: 0,
                tls_session_count: 0,
                tls_bound_probes: 0,
                message_count: 0,
                orphan_count: 0,
                lost_event_count: 0,
            },
        }
    }

    /// A missing parent edge must not connect two independent process trees.
    ///
    /// The removed fallback scanned `parent_map` for a pid that appears as some
    /// other child's parent and answered the ancestor question from it. With two
    /// unrelated trees that turned "we never observed this parent" into a
    /// positive descendant claim, which is fabricated evidence.
    #[test]
    fn missing_parent_edge_does_not_connect_unrelated_trees() {
        let root_a = pid(100, 10);
        let child_a = pid(101, 11);
        let root_b = pid(200, 20);
        let child_b = pid(201, 21);

        let mut parent_map = HashMap::new();
        parent_map.insert(child_a, root_a);
        parent_map.insert(child_b, root_b);
        let snap = snapshot_with(parent_map);

        assert!(snap.is_descendant_or_same(child_a, root_a));
        assert!(snap.is_descendant_or_same(child_b, root_b));
        // Cross-tree claims are unproven, never true.
        assert!(!snap.is_descendant_or_same(child_a, root_b));
        assert!(!snap.is_descendant_or_same(child_b, root_a));
        // The same must hold for the two callers that gate correlation on
        // ancestry: neither cross-process intent/action pairing nor agent
        // ownership may be inferred across the gap.
        assert!(!snap.can_correlate(root_b, child_a));
        assert!(!snap.can_correlate(root_a, child_b));
        assert!(!snap.has_agent_ancestry(child_a));
        assert!(!snap.has_agent_ancestry(child_b));
    }

    /// A node whose own parent edge is missing cannot reach the other tree's root
    /// just because some unrelated child references it as a parent.
    #[test]
    fn unobserved_parent_edge_stays_unresolved() {
        let orphan = pid(300, 30);
        let other_root = pid(400, 40);
        let other_child = pid(401, 41);

        let mut parent_map = HashMap::new();
        parent_map.insert(other_child, other_root);
        // `orphan` appears as a parent value elsewhere, but its own parent was
        // never observed: the walk must stop instead of searching for it.
        parent_map.insert(pid(302, 32), orphan);
        let snap = snapshot_with(parent_map);

        assert!(!snap.is_descendant_or_same(orphan, other_root));
    }

    /// An agent group spans processes the tree walk alone cannot connect.
    ///
    /// Measured 2026-11-23 on MASleuth captures: the intent is proposed by a
    /// child python process (pid 279688) while the file read is executed by its
    /// parent (pid 279682). `can_correlate` only accepted "action is a
    /// descendant of intent", so every real agent action was rejected and the
    /// correlation layer produced zero edges — the graph was never built.
    ///
    /// Two processes that belong to the SAME agent component (the union-find
    /// result) are the same actor by construction; the direction of the process
    /// tree between them is irrelevant.
    #[test]
    fn same_agent_component_correlates_regardless_of_tree_direction() {
        use crate::responsibility::types::AgentId;
        let parent = pid(279682, 100);
        let child = pid(279688, 200);
        let mut parent_map = HashMap::new();
        parent_map.insert(child, parent);
        let mut snap = snapshot_with(parent_map);
        // Both processes belong to one agent component.
        snap.process_to_agents
            .insert(parent, AgentId::from("agent-a"));
        snap.process_to_agents
            .insert(child, AgentId::from("agent-a"));

        // Intent on the child, action on the parent: the tree says "no", the
        // component says "same actor".
        assert!(
            snap.can_correlate(child, parent),
            "an action executed by a sibling/ancestor in the same agent component \
             must correlate with the agent's intent"
        );
        // And the reverse direction still works.
        assert!(snap.can_correlate(parent, child));
    }

    #[test]
    fn different_agent_components_never_correlate() {
        use crate::responsibility::types::AgentId;
        let a = pid(100, 1);
        let b = pid(200, 2);
        let mut snap = snapshot_with(HashMap::new());
        snap.process_to_agents.insert(a, AgentId::from("agent-a"));
        snap.process_to_agents.insert(b, AgentId::from("agent-b"));
        assert!(
            !snap.can_correlate(a, b),
            "two different agents must never be merged by the correlation check"
        );
    }

    /// A spawned child agent is a separate actor even though it is a
    /// descendant. Process causality must not cross a *known* agent boundary:
    /// in a real two-agent capture one `Bash` intent absorbed 27,721 actions
    /// performed by the child agent it had spawned, because `can_correlate`
    /// fell back to the process tree after the agent comparison failed.
    #[test]
    fn a_child_agent_is_not_correlated_with_its_parents_intent() {
        use crate::responsibility::types::AgentId;
        let parent = pid(100, 1);
        let child = pid(200, 2);
        // The child is a real descendant of the parent process.
        let mut snap = snapshot_with(HashMap::from([(child, parent)]));
        snap.process_to_agents
            .insert(parent, AgentId::from("agent-parent"));
        snap.process_to_agents
            .insert(child, AgentId::from("agent-child"));
        assert!(
            !snap.can_correlate(parent, child),
            "a resolved child agent's actions are not evidence for the parent's intent"
        );
        // With the child unresolved, the tree is the only evidence left and the
        // descendant link must still be usable (a hook hidden in a build).
        let mut unresolved = snapshot_with(HashMap::from([(child, parent)]));
        unresolved
            .process_to_agents
            .insert(parent, AgentId::from("agent-parent"));
        assert!(
            unresolved.can_correlate(parent, child),
            "an unattributed descendant must still correlate through the tree"
        );
    }

    #[test]
    fn missing_parent_edge_does_not_stitch_unrelated_trees() {
        // The exact stitch shape in `is_descendant_or_same`: when the walked
        // process has NO parent edge, the code falls back to
        //   parent_map.values().any(|v| v.pid == current.pid)   // "is it some child's parent?"
        // and then answers the ANCESTOR question with
        //   parent_map.values().any(|v| *v == ancestor)          // ANY tree's parent
        //
        // So: tree A records (3,3)->(8,8) and tree B records (4,4)->(9,9).
        // Walking from (8,8) finds no parent edge; pid 8 IS a value elsewhere,
        // so the fallback fires and returns "true" for ancestor (9,9) — a node
        // in a completely unrelated tree. Honest answer: unknown => false.
        let mut parent_map = HashMap::new();
        parent_map.insert(pid(3, 3), pid(8, 8)); // tree A: child3 -> 8
        parent_map.insert(pid(4, 4), pid(9, 9)); // tree B: child4 -> 9
        let snap = snapshot_with(parent_map);

        assert!(
            !snap.is_descendant_or_same(pid(8, 8), pid(9, 9)),
            "an unobserved parent edge must not be repaired from another tree's parent pointers"
        );
    }

    #[test]
    fn missing_parent_edge_does_not_claim_any_ancestor() {
        // Same fallback, narrower: walking from (8,8) toward an ancestor that
        // merely appears as some other child's parent must not succeed.
        let mut parent_map = HashMap::new();
        parent_map.insert(pid(3, 3), pid(8, 8)); // makes pid 8 "a parent"
        parent_map.insert(pid(5, 5), pid(7, 7)); // unrelated parent 7
        let snap = snapshot_with(parent_map);

        assert!(
            !snap.is_descendant_or_same(pid(8, 8), pid(7, 7)),
            "pid 7 being another tree's parent must not make it this tree's ancestor"
        );
    }

    #[test]
    fn observed_chain_still_resolves() {
        // Guard the fix does not over-correct: a fully observed chain must work.
        let mut parent_map = HashMap::new();
        parent_map.insert(pid(2, 2), pid(1, 1));
        parent_map.insert(pid(3, 3), pid(2, 2));
        let snap = snapshot_with(parent_map);
        assert!(snap.is_descendant_or_same(pid(3, 3), pid(1, 1)));
    }
}
