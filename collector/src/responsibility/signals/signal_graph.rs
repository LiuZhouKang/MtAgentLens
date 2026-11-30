// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// SignalGraph — eBPF signal acquisition and live process/tls/message binding.
// Maintains the process tree, TLS-to-message two-hop bindings, thread tracking,
// and orphan buffers. Produces immutable Arc<SignalSnapshot> on demand.

use crate::responsibility::types::{
    MessageId, NativeToolCallObservation, NativeToolCallRef, ProcessId, ResponsibilityError,
    TlsSessionId,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::signal_snapshot::{
    MessageConversationBinding, OrphanMessage, OrphanTls, ProcessExecInfo, ProcessMetadata,
    SignalMetrics, SignalSnapshot, TlsCollision,
};

// ─── Capacity constants ───────────────────────────────────────────────

pub const MAX_PROCESSES: usize = 100_000;

/// Upper bound on remembered ancestry edges. Ancestry is a few bytes per
/// process; phase-2 replay needs it for processes that already exited.
pub const MAX_LINEAGE_MEMORY: usize = 8192;
/// 600 seconds in nanoseconds
pub const PROCESS_TTL_NS: u64 = 600_000_000_000;

/// Upper bound on retained TLS session bindings.
///
/// A collector sees a new `ssl_ptr` for every connection; without a bound the
/// session maps grow with total connections for the whole run. The TTL reuses
/// `PROCESS_TTL_NS`: a session idle for longer than a dead process is retained
/// cannot still be producing evidence.
const MAX_LIVE_TLS_SESSIONS: usize = 8_192;
/// Bound on live non-TLS channels (ADR-0046). Same order as the TLS bound: a
/// Unix-socket-heavy workload can open many, but memory must stay bounded.
const MAX_LIVE_CHANNELS: usize = 8_192;
/// Bound on participants recorded per channel. A shared socket legitimately
/// has many, but a corrupted inode must not let one channel grow unbounded.
const MAX_CHANNEL_PARTICIPANTS: usize = 64;
/// 30 seconds in nanoseconds
pub const ORPHAN_TTL_NS: u64 = 30_000_000_000;

// ─── SignalGraph ──────────────────────────────────────────────────────

/// Live signal graph collecting eBPF events.
///
/// Maintains the process tree, TLS-session bindings, message bindings
/// (both via TLS and direct), thread-to-process tracking, orphan buffers,
/// and diagnostic counters.
///
/// The graph is mutable during collection; consumers read through
/// `snapshot()` which returns an `Arc<SignalSnapshot>`.
/// Live signal graph collecting eBPF events.
///
/// Snapshot-visible state lives in one `Arc<SignalSnapshot>`: `snapshot()` is
/// an Arc clone (O(1)) and mutations use `Arc::make_mut`, which only copies
/// the state when an older snapshot is still alive. Runtime call sites take a
/// snapshot, use it and drop it inside the same event, so the normal path does
/// no whole-graph clone at all.
///
/// Live-only buffers (lineage memory, orphans, collisions, counters) stay
/// outside the Arc; they are not part of the immutable snapshot contract.
/// Canonical order of conversation bindings. The old `snapshot()` sorted rows
/// on every call; maintaining that order at insert time makes the snapshot an
/// Arc clone without changing the frozen contract.
fn binding_cmp(
    left: &MessageConversationBinding,
    right: &MessageConversationBinding,
) -> std::cmp::Ordering {
    (left.process_id.pid, left.process_id.start_time_ns)
        .cmp(&(right.process_id.pid, right.process_id.start_time_ns))
        .then_with(|| left.message_id.as_str().cmp(right.message_id.as_str()))
        .then_with(|| left.conversation_id.cmp(&right.conversation_id))
}

fn insert_binding_sorted(state: &mut SignalSnapshot, row: MessageConversationBinding) {
    let position = state
        .message_conversation_bindings
        .binary_search_by(|probe| binding_cmp(probe, &row));
    match position {
        Ok(_) => {} // exact row already captured (Eq == same canonical row)
        Err(position) => state.message_conversation_bindings.insert(position, row),
    }
}

fn insert_native_observation_sorted(
    state: &mut SignalSnapshot,
    observation: NativeToolCallObservation,
) {
    // The canonical comparator intentionally ignores `message_id`, so equal
    // ranges may contain distinct captured rows; dedupe on full equality and
    // keep the comparator order stable for the snapshot contract.
    match state
        .native_tool_call_observations
        .binary_search_by(|probe| probe.cmp_canonical(&observation))
    {
        Ok(mut index) => {
            while index > 0
                && state.native_tool_call_observations[index - 1].cmp_canonical(&observation)
                    == std::cmp::Ordering::Equal
            {
                index -= 1;
            }
            let mut cursor = index;
            while cursor < state.native_tool_call_observations.len()
                && state.native_tool_call_observations[cursor].cmp_canonical(&observation)
                    == std::cmp::Ordering::Equal
            {
                if state.native_tool_call_observations[cursor] == observation {
                    return;
                }
                cursor += 1;
            }
            state
                .native_tool_call_observations
                .insert(cursor, observation);
        }
        Err(position) => state
            .native_tool_call_observations
            .insert(position, observation),
    }
}

#[derive(Debug, Clone)]
pub struct SignalGraph {
    /// Snapshot-visible state. Kept consistent after every mutation so
    /// `snapshot()` never has to sort, merge or copy.
    state: Arc<SignalSnapshot>,
    /// Live parent edges (the observed ones). `state.parent_map` additionally
    /// carries lineage memory for exited processes, exactly like the old
    /// snapshot merge did; this map is the live-only half used to decide
    /// whether a lineage entry may be forgotten.
    live_parents: HashMap<ProcessId, ProcessId>,
    /// Live-only dedupe index for `state.process_to_tls_sessions`.
    ///
    /// The snapshot keeps the ordered `Vec` (readers need an order-stable
    /// slice), but membership must not be an O(sessions) scan: a long run
    /// re-observes its TLS sessions on every captured message, and a scan per
    /// event made routing quadratic.
    live_tls_owners: std::collections::HashSet<(ProcessId, TlsSessionId)>,
    /// Last observation time per TLS session, used to evict idle bindings.
    tls_last_seen: std::collections::HashMap<TlsSessionId, u64>,
    /// Newest timestamp ever inserted into `tls_last_seen`.
    ///
    /// `enforce_tls_bound` used to derive "now" with `tls_last_seen.values().max()`
    /// on **every** TLS event, then walk the whole map again to collect expired
    /// ids. At the live-session bound that is ~16k probes per event; `perf`
    /// attributed ~50% of the mixed bench's CPU to `observe_tls` +
    /// `enforce_tls_bound` (`__memcmp_avx2_movbe` alone 16%). Tracking the newest
    /// timestamp incrementally removes the first scan entirely.
    tls_newest_seen: u64,
    /// Oldest timestamp currently held in `tls_last_seen`.
    ///
    /// Lets `enforce_tls_bound` skip its TTL scan when `newest - oldest` is
    /// still within `PROCESS_TTL_NS`, which is the common case. Updated on
    /// insert (lower bound) and on eviction (recomputed, because dropping the
    /// oldest is exactly when the cached value goes stale).
    tls_oldest_seen: u64,
    /// Cumulative number of map entries `enforce_tls_bound` has walked.
    ///
    /// A throughput assertion is unusable as a gate: measured 178k-209k ev/s
    /// across five runs (17% spread) on the same binary, because it depends on
    /// machine load. Counting the work instead makes the gate deterministic —
    /// a regression to per-event rescans multiplies this by the live-session
    /// count, which no amount of background noise can hide.
    tls_bound_probes: u64,
    /// Insertion order for FIFO eviction when the size bound is hit.
    tls_order: std::collections::VecDeque<TlsSessionId>,
    /// Append-only child → parent memory.
    ///
    /// `live_parents` drops an entry when the process exits (memory hygiene),
    /// but phase-2 batch correlation replays the whole run *after* every
    /// short-lived build hook has exited. Without a memory the ancestor chain
    /// of an exited `make → sh → python` hook is unknowable, which made network
    /// egress attribution flaky (0 ↔ present across identical runs). Bounded
    /// FIFO: oldest ancestry is forgotten before live processes are.
    lineage_memory: HashMap<ProcessId, ProcessId>,
    lineage_order: std::collections::VecDeque<ProcessId>,
    /// Messages that arrived before their TLS session was bound to a process.
    orphan_messages: Vec<OrphanMessage>,
    /// TLS sessions that arrived before their process exec event.
    orphan_tls: Vec<OrphanTls>,
    /// TLS sessions that were claimed by more than one process.
    tls_collisions: Vec<TlsCollision>,
    /// Last observation per non-TLS channel, for the TTL/FIFO bound (ADR-0046).
    channel_last_seen: HashMap<crate::responsibility::types::ChannelId, u64>,
    channel_newest_seen: u64,
    /// Messages recorded through either path (sum of both maps, matching the
    /// pre-M2b `SignalMetrics::message_count` definition).
    message_count: usize,
    /// Cumulative count of eBPF ring-buffer lost events.
    lost_event_count: u64,
    /// Processes evicted while still marked alive, to keep `MAX_PROCESSES`.
    live_process_evictions: u64,
}

impl SignalGraph {
    // ── Construction ───────────────────────────────────────────────

    pub fn new() -> Self {
        Self {
            state: Arc::new(SignalSnapshot {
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
                    message_count: 0,
                    orphan_count: 0,
                    lost_event_count: 0,
                    tls_bound_probes: 0,
                },
            }),
            live_parents: HashMap::new(),
            live_tls_owners: std::collections::HashSet::new(),
            tls_last_seen: std::collections::HashMap::new(),
            tls_newest_seen: 0,
            tls_oldest_seen: u64::MAX,
            tls_bound_probes: 0,
            tls_order: std::collections::VecDeque::new(),
            lineage_memory: HashMap::new(),
            lineage_order: std::collections::VecDeque::new(),
            orphan_messages: Vec::new(),
            orphan_tls: Vec::new(),
            tls_collisions: Vec::new(),
            channel_last_seen: HashMap::new(),
            channel_newest_seen: 0,
            message_count: 0,
            lost_event_count: 0,
            live_process_evictions: 0,
        }
    }

    #[inline]
    fn state_mut(&mut self) -> &mut SignalSnapshot {
        Arc::make_mut(&mut self.state)
    }

    /// Refresh the snapshot metrics from O(1) counters. Process/TLS counts are
    /// map lengths; message/orphan counts are maintained incrementally.
    fn refresh_metrics(&mut self) {
        let metrics = SignalMetrics {
            process_count: self.state.processes.len(),
            tls_session_count: self.state.tls_to_process.len(),
            message_count: self.message_count,
            orphan_count: self.orphan_messages.len() + self.orphan_tls.len(),
            lost_event_count: self.lost_event_count,
            tls_bound_probes: self.tls_bound_probes,
        };
        self.state_mut().metrics = metrics;
    }

    /// Remove a live parent edge, restoring the bounded lineage memory in the
    /// snapshot-visible map (old snapshot semantics: memory fills exited gaps).
    fn drop_live_parent_edge(&mut self, child: ProcessId) {
        let memory_parent = self.lineage_memory.get(&child).copied();
        self.live_parents.remove(&child);
        let state = self.state_mut();
        state.parent_map.remove(&child);
        if let Some(parent) = memory_parent {
            state.parent_map.insert(child, parent);
        }
    }

    // ── Observe events ─────────────────────────────────────────────

    /// Record a process snapshot (initial process table scan).
    ///
    /// Establishes parent→child relationship, creates metadata entries,
    /// and resolves any orphan TLS sessions waiting for this process.
    pub fn observe_snapshot(
        &mut self,
        child: ProcessId,
        parent: ProcessId,
        info: ProcessExecInfo,
        pgid: Option<u32>,
        ts: u64,
    ) {
        self.observe_process_metadata(child, parent, info, pgid, ts);
    }

    pub fn observe_exec(
        &mut self,
        child: ProcessId,
        parent: ProcessId,
        info: ProcessExecInfo,
        pgid: Option<u32>,
        ts: u64,
    ) {
        self.observe_process_metadata(child, parent, info, pgid, ts);
    }

    fn observe_process_metadata(
        &mut self,
        child: ProcessId,
        parent: ProcessId,
        info: ProcessExecInfo,
        pgid: Option<u32>,
        ts: u64,
    ) {
        // Capacity guard: evict expired, then make room for the new process.
        // The check runs *after* the insert below would exceed the cap, so it
        // evicts `len - MAX + 1` entries rather than one: evicting a single
        // entry before the insert leaves the map at exactly MAX, and the next
        // new process would exceed it again.
        if self.state.processes.len() >= MAX_PROCESSES {
            self.evict_expired(ts);
            let over = self.state.processes.len().saturating_sub(MAX_PROCESSES) + 1;
            for _ in 0..over {
                if self.state.processes.len() < MAX_PROCESSES {
                    break;
                }
                self.drop_one_process();
            }
        }

        {
            let state = self.state_mut();
            // Upsert child metadata.
            // Both closures below are FnOnce, so each needs its own copy.
            let info_update = info.clone();
            let info_insert = info;
            state
                .processes
                .entry(child)
                .and_modify(move |m| {
                    m.comm = info_update.comm.clone();
                    m.first_seen_ns = m.first_seen_ns.min(ts);
                    m.last_seen_ns = m.last_seen_ns.max(ts);
                    m.is_alive = m.exit_time_ns.is_none();
                    if pgid.is_some() {
                        m.pgid = pgid;
                    }
                    // Only overwrite identity signals we actually observed —
                    // an EXEC without a cmdline must not erase a known one.
                    if info_update.cmdline.is_some() {
                        m.cmdline = info_update.cmdline.clone();
                    }
                    if info_update.exe_path.is_some() {
                        m.exe_path = info_update.exe_path.clone();
                    }
                    if info_update.cgroup_unit.is_some() {
                        m.cgroup_unit = info_update.cgroup_unit.clone();
                    }
                })
                .or_insert_with(move || ProcessMetadata {
                    process_id: child,
                    comm: info_insert.comm,
                    pgid,
                    first_seen_ns: ts,
                    last_seen_ns: ts,
                    exit_time_ns: None,
                    exit_code: None,
                    is_alive: true,
                    cmdline: info_insert.cmdline,
                    exe_path: info_insert.exe_path,
                    cgroup_unit: info_insert.cgroup_unit,
                });

            // Upsert parent metadata (lazily discovered)
            if parent.pid != 0 {
                state
                    .processes
                    .entry(parent)
                    .or_insert_with(|| ProcessMetadata {
                        process_id: parent,
                        comm: String::new(),
                        pgid: None,
                        first_seen_ns: ts,
                        last_seen_ns: ts,
                        exit_time_ns: None,
                        exit_code: None,
                        is_alive: true,
                        cmdline: None,
                        exe_path: None,
                        cgroup_unit: None,
                    });
            }
        }

        // Parent-child link (skip PID 1 / init / PID 0)
        if parent.pid != 1 && parent.pid != 0 {
            let existing_parent = self.live_parents.get(&child).copied();
            if existing_parent != Some(parent) {
                {
                    let state = self.state_mut();
                    if let Some(old_parent) = existing_parent
                        && let Some(siblings) = state.child_map.get_mut(&old_parent)
                    {
                        siblings.retain(|c| *c != child);
                    }
                    // Live edges win over lineage memory in the effective map.
                    state.parent_map.insert(child, parent);
                    state.child_map.entry(parent).or_default().push(child);
                }
                self.live_parents.insert(child, parent);
                self.remember_lineage(child, parent);
            }
        }

        // Resolve orphan TLS sessions that might match this process
        self.resolve_orphan_tls_for_process(child, ts);
        self.refresh_metrics();
    }

    /// Remember an ancestry edge for phase-2 replay, bounded by
    /// [`MAX_LINEAGE_MEMORY`] oldest-first.
    fn remember_lineage(&mut self, child: ProcessId, parent: ProcessId) {
        if self.lineage_memory.insert(child, parent).is_none() {
            self.lineage_order.push_back(child);
        }
        while self.lineage_order.len() > MAX_LINEAGE_MEMORY {
            let Some(oldest) = self.lineage_order.pop_front() else {
                break;
            };
            // Keep live edges: the live map is authoritative while the child runs.
            if !self.live_parents.contains_key(&oldest) {
                self.lineage_memory.remove(&oldest);
            }
        }
    }

    /// Record a process EXIT event.
    pub fn observe_exit(&mut self, process_id: ProcessId, exit_code: i32, ts: u64) {
        let state = self.state_mut();
        if let Some(meta) = state.processes.get_mut(&process_id) {
            meta.exit_time_ns = Some(ts);
            meta.exit_code = Some(exit_code);
            meta.is_alive = false;
            meta.last_seen_ns = ts;
        }
    }

    /// Record an optional request-declared conversation/session hint.
    ///
    /// The id is read from the request metadata (for example Claude Code's
    /// JSON-encoded `metadata.user_id` carrying `session_id`). The plaintext
    /// request is observed through TLS capture; the hint is not proof of a
    /// distinct actor and need not be present on every request.
    pub fn observe_conversation(&mut self, process_id: ProcessId, conversation_id: &str, _ts: u64) {
        if conversation_id.is_empty() {
            return;
        }
        let state = self.state_mut();
        let entry = state
            .conversation_to_processes
            .entry(conversation_id.to_string())
            .or_default();
        if !entry.contains(&process_id) {
            entry.push(process_id);
        }
        let per_process = state
            .process_to_conversations
            .entry(process_id)
            .or_default();
        if !per_process.iter().any(|id| id == conversation_id) {
            per_process.push(conversation_id.to_string());
        }
    }

    /// Remove every trace of one TLS session binding.
    fn drop_tls_session(&mut self, session: &TlsSessionId) {
        self.drop_tls_session_inner(session, false)
    }

    /// Drop a session that the caller has already popped off `tls_order`.
    ///
    /// `tls_order.retain()` is O(n); running it once per evicted session made
    /// FIFO eviction O(k*n) and showed up as the second-largest cost in
    /// `observe_tls` after the TTL scans were removed. The FIFO path already
    /// knows the id is at the front, so it must not scan for it.
    fn drop_dequeued_tls_session(&mut self, session: &TlsSessionId) {
        self.drop_tls_session_inner(session, true)
    }

    fn drop_tls_session_inner(&mut self, session: &TlsSessionId, already_dequeued: bool) {
        let removed = self.tls_last_seen.remove(session);
        // The cached oldest may have just been evicted. Recomputing costs one
        // pass, but only on the eviction path — never on the per-event path that
        // used to pay for it. When the cache is still valid this is a single
        // comparison.
        // Do **not** rebuild `tls_oldest_seen` here.
        //
        // It used to be recomputed with `values().min()` whenever the evicted
        // session was the cached oldest — and under sustained FIFO eviction that
        // is every single drop, making eviction O(live) per drop and the whole
        // run O(k*live). `perf record -e instructions` attributed 17.67% of the
        // run to this function because of it.
        //
        // The cache only has to answer "can anything be expired?". Leaving a
        // stale-low value is safe: `enforce_tls_bound` then does its TTL scan,
        // finds nothing, and refreshes the cache from the same pass it already
        // walks. Eviction therefore never pays for a rescan.
        let _ = removed;
        if !already_dequeued {
            self.tls_order.retain(|candidate| candidate != session);
        }
        // Every structure keyed by the session has to be cleared together.
        // `tls_participants` was missed by the first version of this fix, which
        // left it growing with total connections while the other maps were
        // bounded — measured 200k entries at 1M request events.
        self.state_mut().tls_participants.remove(session);
        let owner = self.state_mut().tls_to_process.remove(session);
        if let Some(owner) = owner {
            self.live_tls_owners.remove(&(owner, session.clone()));
            if let Some(sessions) = self.state_mut().process_to_tls_sessions.get_mut(&owner) {
                sessions.retain(|candidate| candidate != session);
            }
        }
    }

    /// Bind a TLS session to a process, diagnose collisions and resolve orphans.
    pub fn observe_tls(&mut self, process_id: ProcessId, tls_session: TlsSessionId, ts: u64) {
        // Collision detection (read-only before mutation).
        if let Some(&existing) = self.state.tls_to_process.get(&tls_session)
            && existing != process_id
        {
            self.tls_collisions.push(TlsCollision {
                tls_session: tls_session.clone(),
                process_a: existing,
                process_b: process_id,
            });
            // Overwrite with new binding (latest wins)
        }

        // Membership is a live-only set so re-observing a session stays O(1);
        // the ordered Vec inside the snapshot stays the read contract.
        let previous_owner = self.state.tls_to_process.get(&tls_session).copied();
        let rebind = previous_owner.is_some_and(|existing| existing != process_id);
        if rebind && let Some(existing) = previous_owner {
            self.live_tls_owners
                .remove(&(existing, tls_session.clone()));
        }
        let fresh = self
            .live_tls_owners
            .insert((process_id, tls_session.clone()));
        {
            let state = self.state_mut();
            if rebind
                && let Some(existing) = previous_owner
                && let Some(sessions) = state.process_to_tls_sessions.get_mut(&existing)
            {
                sessions.retain(|session| session != &tls_session);
            }
            state.tls_to_process.insert(tls_session.clone(), process_id);
            if fresh {
                state
                    .process_to_tls_sessions
                    .entry(process_id)
                    .or_default()
                    .push(tls_session.clone());
            }
        }
        let was_absent = self.tls_last_seen.insert(tls_session.clone(), ts).is_none();
        if ts > self.tls_newest_seen {
            self.tls_newest_seen = ts;
        }
        if was_absent && ts < self.tls_oldest_seen {
            self.tls_oldest_seen = ts;
        }
        if fresh {
            self.tls_order.push_back(tls_session.clone());
        }
        self.note_tls_participant(&tls_session, process_id);
        // Also register as orphan-TLS temporarily if process wasn't known
        // (resolved by future observe_exec)
        if !self.state.processes.contains_key(&process_id) {
            self.orphan_tls.push(OrphanTls {
                tls_session: tls_session.clone(),
                process_id,
                ts_ns: ts,
            });
        }
        // Resolve orphan messages waiting for this TLS session
        self.resolve_orphan_messages_for_tls(&tls_session, process_id, ts);
        self.enforce_tls_bound();
        self.refresh_metrics();
    }

    /// Keep the TLS binding maps bounded.
    ///
    /// Idle sessions are dropped first (TTL), then the oldest are dropped FIFO
    /// until the size bound holds. Dropping a binding only loses the "this
    /// connection belonged to that process" hint for a connection that has gone
    /// quiet; the evidence already written keeps its own references.
    fn enforce_tls_bound(&mut self) {
        // Only walk the map when something can actually be expired. Tracking the
        // *oldest* observation lets the common case (nothing stale) skip the
        // scan entirely; the TTL scan then costs one pass only when it will
        // evict. Before this, every TLS event paid two full passes over all live
        // sessions.
        let now_ns = self.tls_newest_seen;
        if now_ns.saturating_sub(self.tls_oldest_seen) > PROCESS_TTL_NS {
            self.tls_bound_probes = self
                .tls_bound_probes
                .saturating_add(self.tls_last_seen.len() as u64);
            let expired: Vec<TlsSessionId> = self
                .tls_last_seen
                .iter()
                .filter(|(_, last)| now_ns.saturating_sub(**last) > PROCESS_TTL_NS)
                .map(|(session, _)| session.clone())
                .collect();
            for session in expired {
                self.drop_tls_session(&session);
            }
            // Refresh the oldest-timestamp cache from the pass we just paid for.
            // `drop_tls_session` deliberately no longer maintains it (that was
            // O(live) per drop); this is the one place that walks the map, so it
            // is the one place that can restore an exact value.
            self.tls_oldest_seen = self
                .tls_last_seen
                .values()
                .copied()
                .min()
                .unwrap_or(u64::MAX);
        }
        while self.tls_to_process_len() > MAX_LIVE_TLS_SESSIONS
            || self.state.tls_participants.len() > MAX_LIVE_TLS_SESSIONS
        {
            let Some(oldest) = self.tls_order.pop_front() else {
                break;
            };
            self.drop_dequeued_tls_session(&oldest);
        }
    }

    fn tls_to_process_len(&self) -> usize {
        self.state.tls_to_process.len()
    }

    /// Record that a process took part in a TLS session.
    fn note_tls_participant(&mut self, tls_session: &TlsSessionId, process_id: ProcessId) {
        let state = self.state_mut();
        let participants = state
            .tls_participants
            .entry(tls_session.clone())
            .or_default();
        if !participants.contains(&process_id) {
            participants.push(process_id);
        }
    }

    /// Record a process observed on a non-TLS channel (ADR-0046).
    ///
    /// Mirrors [`Self::observe_tls`] but keeps the participant list
    /// append-only: a Unix socket has no "owner" concept the way an OpenSSL
    /// session does, and both endpoints legitimately appear on it. The bound is
    /// enforced so a long run cannot grow the map without limit.
    pub fn observe_channel(
        &mut self,
        process_id: ProcessId,
        channel_id: crate::responsibility::types::ChannelId,
        ts: u64,
    ) {
        {
            let state = self.state_mut();
            let participants = state
                .channel_participants
                .entry(channel_id.clone())
                .or_default();
            if !participants.contains(&process_id) {
                participants.push(process_id);
            }
            if participants.len() > MAX_CHANNEL_PARTICIPANTS {
                participants.truncate(MAX_CHANNEL_PARTICIPANTS);
            }
        }
        self.channel_last_seen.insert(channel_id, ts);
        if ts > self.channel_newest_seen {
            self.channel_newest_seen = ts;
        }
        self.enforce_channel_bound();
        self.refresh_metrics();
    }

    /// Keep the channel participant map bounded (TTL + FIFO), mirroring the
    /// TLS bound so an unmodelled transport cannot grow memory without limit.
    fn enforce_channel_bound(&mut self) {
        let now_ns = self.channel_newest_seen;
        let expired: Vec<crate::responsibility::types::ChannelId> = self
            .channel_last_seen
            .iter()
            .filter(|(_, seen)| now_ns.saturating_sub(**seen) > PROCESS_TTL_NS)
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.channel_last_seen.remove(&id);
            let state = self.state_mut();
            state.channel_participants.remove(&id);
        }
        while self.state.channel_participants.len() > MAX_LIVE_CHANNELS {
            let Some(oldest) = self
                .channel_last_seen
                .iter()
                .min_by_key(|(_, seen)| **seen)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            self.channel_last_seen.remove(&oldest);
            self.state_mut().channel_participants.remove(&oldest);
        }
    }

    /// Record a message observed on a TLS session.
    ///
    /// If the TLS session is already bound to a process, the message is
    /// added directly. Otherwise it is buffered as an orphan until the
    /// TLS binding arrives.
    pub fn observe_message_via_tls(&mut self, tls_session: TlsSessionId, msg_id: MessageId) {
        let bound_process = self.state.tls_to_process.get(&tls_session).copied();
        let mut added = 1usize; // always recorded in tls_to_messages
        {
            let state = self.state_mut();
            state
                .tls_to_messages
                .entry(tls_session)
                .or_default()
                .push(msg_id.clone());
            // If TLS is already bound to a process, also record in direct map
            // (for fast queries via messages_for_process).
            if let Some(process_id) = bound_process {
                state
                    .direct_process_messages
                    .entry(process_id)
                    .or_default()
                    .push(msg_id);
                added += 1;
            }
        }
        self.message_count = self.message_count.saturating_add(added);
        self.refresh_metrics();
    }

    /// Record a message directly bound to a process (no TLS path available).
    pub fn observe_message_direct(&mut self, process_id: ProcessId, msg_id: MessageId) {
        {
            let state = self.state_mut();
            state
                .direct_process_messages
                .entry(process_id)
                .or_default()
                .push(msg_id);
        }
        self.message_count = self.message_count.saturating_add(1);
        self.refresh_metrics();
    }

    /// Record one message captured for `process_id`, optionally naming the
    /// connection it was observed on.
    ///
    /// The process link is always kept: it is the captured fact that lets the
    /// authoritative resolver see the message. The TLS link is added only when
    /// the event itself named it; a connection that is not yet bound is still
    /// recorded under that key rather than attached to another session.
    pub fn observe_message(
        &mut self,
        process_id: ProcessId,
        tls_session: Option<TlsSessionId>,
        msg_id: MessageId,
    ) {
        let mut added = 1usize; // direct process link is always kept
        {
            let state = self.state_mut();
            if let Some(tls_session) = tls_session {
                state
                    .tls_to_messages
                    .entry(tls_session)
                    .or_default()
                    .push(msg_id.clone());
                added += 1;
            }
            state
                .direct_process_messages
                .entry(process_id)
                .or_default()
                .push(msg_id);
        }
        self.message_count = self.message_count.saturating_add(added);
        self.refresh_metrics();
    }

    /// Record the request-declared conversation/session id for one observed
    /// message.
    ///
    /// Only a uniquely parsed request declaration reaches this method. The
    /// row names the process and message actually observed, so it is a
    /// captured association, not an inferred session/role/time anchor.
    /// Conflicting rows are retained as distinct facts.
    pub fn observe_message_conversation(
        &mut self,
        process_id: ProcessId,
        message_id: MessageId,
        conversation_id: &str,
    ) {
        if conversation_id.is_empty() {
            return;
        }
        let row = MessageConversationBinding {
            process_id,
            message_id,
            conversation_id: conversation_id.to_string(),
        };
        let state = self.state_mut();
        insert_binding_sorted(state, row);
    }

    /// Record one structured native call reference for a message.
    ///
    /// Called before intent deduplication so a re-observed request message
    /// keeps its raw reference even when its intent is suppressed. Only the
    /// captured row is stored; no agent or conversation is assigned here.
    pub fn observe_native_tool_call(
        &mut self,
        process_id: ProcessId,
        message_id: MessageId,
        native_tool_call: NativeToolCallRef,
        declared_conversation_id: Option<String>,
    ) {
        if native_tool_call.id.trim().is_empty() {
            return;
        }
        let observation = NativeToolCallObservation {
            process_id,
            message_id,
            native_tool_call,
            declared_conversation_id: declared_conversation_id.filter(|id| !id.is_empty()),
        };
        let state = self.state_mut();
        insert_native_observation_sorted(state, observation);
    }

    /// Processes evicted while still marked alive to keep `MAX_PROCESSES`.
    pub fn live_process_evictions(&self) -> u64 {
        self.live_process_evictions
    }

    /// Record a thread → process binding (normally supplied by the eBPF layer).
    pub fn observe_thread(&mut self, tid: u32, process_id: ProcessId) {
        let state = self.state_mut();
        state.thread_to_process.insert(tid, process_id);
    }

    // ── Lost events ────────────────────────────────────────────────

    /// Cumulative lost-event counter from the capture layer.
    pub fn lost_event_count(&self) -> u64 {
        self.lost_event_count
    }

    /// Set the cumulative lost-event counter (absolute value) and refresh the
    /// snapshot metrics so a reader never sees a stale loss count.
    pub fn record_lost_events(&mut self, total: u64) {
        if self.lost_event_count != total {
            self.lost_event_count = total;
            self.refresh_metrics();
        }
    }

    // ── Eviction ───────────────────────────────────────────────────

    /// Evict expired processes and orphans.
    ///
    /// - Processes with `exit_time_ns` past `PROCESS_TTL_NS` and no living children
    ///   are removed.
    /// - Orphans older than `ORPHAN_TTL_NS` are dropped.
    pub fn evict_expired(&mut self, now_ns: u64) {
        // Collect dead processes eligible for eviction
        let dead: HashSet<ProcessId> = self
            .state
            .processes
            .iter()
            .filter(|(_id, meta)| {
                if meta.is_alive {
                    return false;
                }
                if let Some(exit_ns) = meta.exit_time_ns
                    && now_ns.saturating_sub(exit_ns) < PROCESS_TTL_NS
                {
                    return false;
                }
                true
            })
            .map(|(id, _)| *id)
            .collect();

        // Exclude processes that have living children
        let to_remove: HashSet<ProcessId> = dead
            .iter()
            .filter(|pid| {
                self.state
                    .child_map
                    .get(pid)
                    .map(|children| {
                        !children.iter().any(|c| {
                            self.state
                                .processes
                                .get(c)
                                .map(|m| m.is_alive)
                                .unwrap_or(false)
                        })
                    })
                    .unwrap_or(true) // no children → safe to remove
            })
            .copied()
            .collect();

        // Remove dead processes and clean up their edges
        let mut removed_messages = 0usize;
        for pid in &to_remove {
            {
                let state = self.state_mut();
                for children in state.child_map.values_mut() {
                    children.retain(|c| c != pid);
                }
                state.child_map.retain(|_, children| !children.is_empty());
                state.processes.remove(pid);
                removed_messages += state
                    .direct_process_messages
                    .remove(pid)
                    .map(|messages| messages.len())
                    .unwrap_or(0);
            }
            self.drop_live_parent_edge(*pid);
        }
        self.message_count = self.message_count.saturating_sub(removed_messages);

        // Evict expired orphans
        self.orphan_messages
            .retain(|o| now_ns.saturating_sub(o.ts_ns) < ORPHAN_TTL_NS);
        self.orphan_tls
            .retain(|o| now_ns.saturating_sub(o.ts_ns) < ORPHAN_TTL_NS);
        self.refresh_metrics();
    }

    // ── Snapshot ───────────────────────────────────────────────────

    /// Produce an immutable snapshot of the current signal state.
    ///
    /// O(1): the snapshot-visible state is already exactly what a reader must
    /// see (merged parent map, canonical row order, up-to-date metrics), so
    /// this is an Arc clone. The next mutation copies the state only if this
    /// snapshot is still alive (`Arc::make_mut`), which keeps old snapshots
    /// isolated without a per-snapshot deep copy.
    pub fn snapshot(&self) -> Arc<SignalSnapshot> {
        Arc::clone(&self.state)
    }

    /// Test-only identity of the COW allocation. If a caller holds a snapshot
    /// across a mutation, `Arc::make_mut` must clone and this pointer changes;
    /// routing tests use it to pin the "drop transient snapshot before mutate"
    /// rule.
    #[cfg(test)]
    pub(crate) fn state_ptr(&self) -> usize {
        Arc::as_ptr(&self.state) as usize
    }

    // ── Persistence ────────────────────────────────────────────────

    /// Reconstruct a `SignalGraph` from a SQLite connection.
    ///
    /// Reads the process tree, TLS bindings, and message bindings from
    /// the persistence layer.
    pub fn from_persistence(
        _conn: &rusqlite::Connection,
    ) -> Result<SignalGraph, ResponsibilityError> {
        Err(ResponsibilityError {
            code: "FROM_PERSISTENCE_UNIMPLEMENTED".into(),
            message: "SignalGraph::from_persistence is not yet implemented — pending persistence schema redesign (27 tables)".into(),
            module: "signals/signal_graph".into(),
        })
    }

    // ── Internal helpers ───────────────────────────────────────────

    /// Resolve orphan messages that belong to a now-bound TLS session.
    fn resolve_orphan_messages_for_tls(
        &mut self,
        tls_session: &TlsSessionId,
        process_id: ProcessId,
        _ts: u64,
    ) {
        // Find orphan messages for this TLS session
        let mut resolved = Vec::new();
        self.orphan_messages.retain(|orphan| {
            if orphan
                .tls_session
                .as_ref()
                .map(|t| t == tls_session)
                .unwrap_or(false)
            {
                resolved.push(orphan.msg_id.clone());
                false // remove from orphans
            } else {
                true // keep
            }
        });

        // Add resolved messages to the direct map for fast queries
        if !resolved.is_empty() {
            let mut added = 0usize;
            {
                let state = self.state_mut();
                let entry = state.direct_process_messages.entry(process_id).or_default();
                for msg in resolved {
                    if !entry.contains(&msg) {
                        entry.push(msg);
                        added += 1;
                    }
                }
            }
            self.message_count = self.message_count.saturating_add(added);
        }
    }

    /// Resolve orphan TLS sessions that match a newly discovered process.
    fn resolve_orphan_tls_for_process(&mut self, process_id: ProcessId, _ts: u64) {
        self.orphan_tls.retain(|orphan| {
            if orphan.process_id == process_id {
                // Already resolved via the observe_tls insertion; just clean up
                false
            } else {
                true
            }
        });
    }

    /// Drop one process when capacity is exceeded.
    ///
    /// Prefers dead processes with no children; if none, drops the
    /// oldest dead process.
    fn drop_one_process(&mut self) {
        // Prefer dead, childless processes
        let candidate = self
            .state
            .processes
            .iter()
            .filter(|(id, meta)| {
                !meta.is_alive
                    && self
                        .state
                        .child_map
                        .get(id)
                        .map(|c| c.is_empty())
                        .unwrap_or(true)
            })
            .min_by_key(|(_id, meta)| meta.last_seen_ns)
            .map(|(pid, _)| *pid);

        if let Some(pid) = candidate {
            self.remove_process_locked(pid);
            return;
        }

        // Fallback 1: drop the oldest dead process.
        let candidate = self
            .state
            .processes
            .iter()
            .filter(|(_, meta)| !meta.is_alive)
            .min_by_key(|(_, meta)| meta.last_seen_ns)
            .map(|(pid, _)| *pid);

        if let Some(pid) = candidate {
            self.remove_process_locked(pid);
            return;
        }

        // Fallback 2: every process is alive, so the cap was previously
        // unenforceable. Evict the least-recently-seen process instead of
        // exceeding the cap: a process not seen for a long time is more likely
        // to be gone than one seen recently, and keeping the map bounded matters
        // more than keeping a stale entry. The removal is counted so the loss of
        // lineage is observable rather than silent.
        let stale = self
            .state
            .processes
            .iter()
            .min_by_key(|(_, meta)| meta.last_seen_ns)
            .map(|(pid, _)| *pid);
        if let Some(pid) = stale {
            self.live_process_evictions = self.live_process_evictions.saturating_add(1);
            self.remove_process_locked(pid);
        }
    }

    /// Remove one process and its edges/messages, preserving lineage memory in
    /// the effective parent map (same result as the old snapshot merge).
    fn remove_process_locked(&mut self, pid: ProcessId) {
        let mut removed_messages = 0usize;
        {
            let state = self.state_mut();
            state.processes.remove(&pid);
            for children in state.child_map.values_mut() {
                children.retain(|c| *c != pid);
            }
            state.child_map.retain(|_, c| !c.is_empty());
            removed_messages += state
                .direct_process_messages
                .remove(&pid)
                .map(|messages| messages.len())
                .unwrap_or(0);
        }
        self.message_count = self.message_count.saturating_sub(removed_messages);
        self.drop_live_parent_edge(pid);
        self.refresh_metrics();
    }
}

impl Default for SignalGraph {
    fn default() -> Self {
        Self::new()
    }
}

// ─── Tests ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_tls_session_stays_visible_to_every_observed_participant() {
        let mut graph = SignalGraph::new();
        let parent = pid(300, 30);
        let child = pid(301, 31);
        let shared = tls("shared-socket");
        graph.observe_tls(parent, shared.clone(), 100);
        graph.observe_tls(child, shared.clone(), 200);
        let snapshot = graph.snapshot();

        // Ownership stays last-writer (see
        // `tls_reverse_index_tracks_owner_and_moves_on_collision`): the owner
        // index answers "who owns it now", not "who was seen on it".
        assert_eq!(snapshot.process_for_tls(&shared), Some(child));
        assert!(snapshot.tls_sessions_for_process(parent).is_empty());

        // Both participants stay visible through the participant view, so a
        // shared socket does not erase the earlier process's evidence.
        assert!(snapshot.is_tls_participant(&shared, parent));
        assert!(snapshot.is_tls_participant(&shared, child));
        assert_eq!(
            snapshot.tls_sessions_participated_by(parent),
            vec![shared.clone()]
        );
        assert_eq!(snapshot.tls_sessions_participated_by(child), vec![shared]);
    }

    #[test]
    fn shared_tls_collision_does_not_project_messages_to_latest_owner() {
        let mut g = SignalGraph::new();
        let first = pid(100, 10);
        let second = pid(200, 20);
        let session = tls("shared-socket");
        let first_message = msg("first-message");
        let second_message = msg("second-message");

        g.observe_tls(first, session.clone(), 100);
        g.observe_message(first, Some(session.clone()), first_message.clone());
        g.observe_tls(second, session.clone(), 200);
        g.observe_message(second, Some(session.clone()), second_message.clone());

        let snapshot = g.snapshot();
        assert_eq!(snapshot.process_for_tls(&session), Some(second));
        assert_eq!(
            snapshot.messages_for_process(first),
            vec![first_message.clone()]
        );
        assert_eq!(
            snapshot.messages_for_process(second),
            vec![second_message.clone()]
        );
    }

    fn pid(id: u32, start: u64) -> ProcessId {
        ProcessId::new(id, start)
    }

    fn tls(s: &str) -> TlsSessionId {
        TlsSessionId::from(s)
    }

    fn msg(s: &str) -> MessageId {
        MessageId::from(s)
    }

    #[test]
    fn snapshot_does_not_revive_a_dead_process_and_preserves_time_bounds() {
        let mut graph = SignalGraph::new();
        let child = pid(42, 123);
        graph.observe_exec(
            child,
            pid(0, 0),
            ProcessExecInfo {
                comm: "client".into(),
                ..Default::default()
            },
            Some(7),
            10,
        );
        graph.observe_exit(child, 0, 20);
        graph.observe_snapshot(
            child,
            pid(0, 0),
            ProcessExecInfo {
                comm: "client".into(),
                ..Default::default()
            },
            Some(7),
            30,
        );
        let snapshot = graph.snapshot();
        let process = snapshot.get_process(42, 123).unwrap();
        assert!(!process.is_alive);
        assert_eq!(process.first_seen_ns, 10);
    }

    #[test]
    fn exec_records_cmdline_and_cgroup() {
        let mut g = SignalGraph::new();
        let child = pid(100, 1);

        g.observe_exec(
            child,
            pid(50, 0),
            ProcessExecInfo {
                comm: "node".to_string(),
                cmdline: Some("node /opt/openclaw/dist/index.js gateway".to_string()),
                exe_path: Some("/usr/bin/node".to_string()),
                cgroup_unit: Some("openclaw-gateway.service".to_string()),
            },
            None,
            1,
        );

        let snap = g.snapshot();
        let meta = snap.get_process(100, 1).expect("process should exist");
        assert_eq!(meta.comm, "node");
        assert_eq!(
            meta.cmdline.as_deref(),
            Some("node /opt/openclaw/dist/index.js gateway")
        );
        assert_eq!(meta.exe_path.as_deref(), Some("/usr/bin/node"));
        assert_eq!(
            meta.cgroup_unit.as_deref(),
            Some("openclaw-gateway.service")
        );
    }

    #[test]
    fn test_exec_builds_parent_child_tree() {
        let mut g = SignalGraph::new();
        let parent = pid(100, 1000);
        let child = pid(200, 2000);

        g.observe_exec(
            child,
            parent,
            ProcessExecInfo {
                comm: "myapp".into(),
                ..Default::default()
            },
            None,
            2000,
        );

        let snap = g.snapshot();
        assert_eq!(snap.get_parent(child), Some(parent));
        assert_eq!(snap.get_children(parent), &[child]);
        assert!(snap.get_process(100, 1000).is_some());
        assert_eq!(
            snap.get_process(100, 1000).unwrap().comm,
            "" // parent comm not set (lazy)
        );
        assert_eq!(snap.get_process(200, 2000).unwrap().comm, "myapp");
    }

    #[test]
    fn test_pid1_is_skipped_as_parent() {
        let mut g = SignalGraph::new();
        let init = pid(1, 0);
        let child = pid(200, 2000);

        g.observe_exec(
            child,
            init,
            ProcessExecInfo {
                comm: "daemon".into(),
                ..Default::default()
            },
            None,
            2000,
        );

        let snap = g.snapshot();
        assert_eq!(snap.get_parent(child), None);
        assert!(snap.get_process(200, 2000).is_some());
    }

    #[test]
    fn test_tls_and_message_binding() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1000);
        let tls_id = tls("tls-abc");

        g.observe_tls(proc, tls_id.clone(), 1000);
        g.observe_message_via_tls(tls_id.clone(), msg("msg-1"));

        let snap = g.snapshot();
        assert_eq!(snap.process_for_tls(&tls_id), Some(proc));
        assert_eq!(snap.messages_for_process(proc), vec![msg("msg-1")]);
    }

    #[test]
    fn message_conversation_binding_is_recorded_once_and_snapshotted() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1000);
        let message = msg("msg-anchored");

        g.observe_message_conversation(proc, message.clone(), "conv-a");
        g.observe_message_conversation(proc, message.clone(), "conv-a");
        g.observe_message_conversation(proc, message.clone(), "conv-b");

        let snap = g.snapshot();
        assert_eq!(
            snap.message_conversations().len(),
            2,
            "identical anchor rows are a single captured fact; conflicts stay distinct"
        );
        assert!(snap.message_conversations().iter().any(|row| {
            row.process_id == proc && row.message_id == message && row.conversation_id == "conv-a"
        }));
    }

    #[test]
    fn test_message_direct_path() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1000);

        g.observe_message_direct(proc, msg("direct-msg"));

        let snap = g.snapshot();
        assert_eq!(snap.messages_for_process(proc), vec![msg("direct-msg")]);
    }

    #[test]
    fn test_tls_collision_detection() {
        let mut g = SignalGraph::new();
        let proc_a = pid(100, 1000);
        let proc_b = pid(200, 2000);
        let tls_id = tls("tls-abc");

        g.observe_tls(proc_a, tls_id.clone(), 1000);
        g.observe_tls(proc_b, tls_id.clone(), 2000);

        let snap = g.snapshot();
        // Latest binding wins
        assert_eq!(snap.process_for_tls(&tls_id), Some(proc_b));
        assert_eq!(snap.metrics().lost_event_count, 0);
    }

    #[test]
    fn test_orphan_message_resolved_when_tls_arrives() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1000);
        let tls_id = tls("tls-late");

        // Message arrives first (orphaned)
        g.observe_message_via_tls(tls_id.clone(), msg("msg-orphan"));

        // TLS binding arrives later
        g.observe_tls(proc, tls_id.clone(), 2000);

        let snap = g.snapshot();
        assert!(snap.messages_for_process(proc).contains(&msg("msg-orphan")));
    }

    #[test]
    fn test_exit_updates_metadata() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1000);

        g.observe_exec(
            proc,
            pid(1, 0),
            ProcessExecInfo {
                comm: "test".into(),
                ..Default::default()
            },
            None,
            1000,
        );
        g.observe_exit(proc, 0, 5000);

        let snap = g.snapshot();
        let meta = snap.get_process(100, 1000).unwrap();
        assert!(!meta.is_alive);
        assert_eq!(meta.exit_time_ns, Some(5000));
        assert_eq!(meta.exit_code, Some(0));
    }

    #[test]
    fn test_is_descendant_or_same_direct() {
        let mut g = SignalGraph::new();
        let a = pid(10, 0);
        let b = pid(20, 1);

        // a is parent of b
        g.observe_exec(
            b,
            a,
            ProcessExecInfo {
                comm: "child".into(),
                ..Default::default()
            },
            None,
            1000,
        );

        let snap = g.snapshot();
        assert!(snap.is_descendant_or_same(b, a));
        assert!(snap.is_descendant_or_same(b, b));
        assert!(!snap.is_descendant_or_same(a, b));
    }

    #[test]
    fn test_is_descendant_or_same_deep_chain() {
        let mut g = SignalGraph::new();
        let root = pid(50, 0);
        let mut prev = root;
        let mut children = Vec::new();

        for i in 0..10 {
            let child = pid(100 + i as u32, i as u64);
            g.observe_exec(
                child,
                prev,
                ProcessExecInfo {
                    comm: "node".into(),
                    ..Default::default()
                },
                None,
                i as u64,
            );
            children.push(child);
            prev = child;
        }

        let snap = g.snapshot();
        let leaf = children.last().unwrap();
        assert!(snap.is_descendant_or_same(*leaf, root));

        // Middle node NOT descendant of leaf
        assert!(!snap.is_descendant_or_same(children[2], *leaf));
    }

    #[test]
    fn test_cycle_detection_in_descendant_check() {
        let mut g = SignalGraph::new();
        let a = pid(10, 1);
        let b = pid(20, 2);
        let c = pid(30, 3);

        // Create a cycle: a → b → c → a
        g.observe_exec(
            b,
            a,
            ProcessExecInfo {
                comm: "b".into(),
                ..Default::default()
            },
            None,
            1,
        );
        g.observe_exec(
            c,
            b,
            ProcessExecInfo {
                comm: "c".into(),
                ..Default::default()
            },
            None,
            2,
        );
        // Manually create cycle (override parent): a's parent is now c
        g.observe_exec(
            a,
            c,
            ProcessExecInfo {
                comm: "a-cycle".into(),
                ..Default::default()
            },
            None,
            3,
        );

        let snap = g.snapshot();
        // b IS reachable from a via a→c→b (2 steps), so is_descendant_or_same
        // correctly returns true. The cycle (b→a) is not traversed because
        // the ancestor is found first. This test primarily validates that
        // the function does not loop infinitely on corrupted trees.
        assert!(snap.is_descendant_or_same(a, b));
        // However, b is not a descendant of a (walking up from b: b → a → c → b → cycle)
        // Since the function walks up from the first arg toward the second:
        // is_descendant_or_same(process_id, ancestor) checks if process_id is
        // a descendant of ancestor. So:
        // is_descendant_or_same(a, b): walk up from a → c → b → found! true.
        // is_descendant_or_same(b, a): walk up from b → a → found! true (cycle shortcut).
        // Both directions return true due to the cycle — this is expected since
        // the data is corrupted and the cycle creates ambiguous ancestry.
    }

    #[test]
    fn test_deep_descendant_capped_at_max_depth() {
        let mut g = SignalGraph::new();
        let root = pid(1, 0);
        let mut prev = root;

        // Create a very deep chain (> MAX_DESCENDANT_DEPTH)
        for i in 0..300u64 {
            let child = pid(1000 + i as u32, i);
            g.observe_exec(
                child,
                prev,
                ProcessExecInfo {
                    comm: "deep".into(),
                    ..Default::default()
                },
                None,
                i,
            );
            prev = child;
        }

        let snap = g.snapshot();
        // Should not overflow, returns false beyond max depth
        let deep_leaf = pid(1000 + 299, 299);
        assert!(!snap.is_descendant_or_same(deep_leaf, root));
    }

    #[test]
    fn test_can_correlate() {
        let mut g = SignalGraph::new();
        let intent = pid(100, 0);
        let action = pid(200, 1);

        g.observe_exec(
            action,
            intent,
            ProcessExecInfo {
                comm: "action".into(),
                ..Default::default()
            },
            None,
            1000,
        );

        let snap = g.snapshot();
        assert!(snap.can_correlate(intent, action));
        assert!(!snap.can_correlate(action, intent));
    }

    #[test]
    fn test_metrics() {
        let mut g = SignalGraph::new();
        g.observe_exec(
            pid(100, 1),
            pid(50, 0),
            ProcessExecInfo {
                comm: "test".into(),
                ..Default::default()
            },
            None,
            1,
        );
        g.observe_tls(pid(100, 1), tls("tls-1"), 2);
        g.observe_message_via_tls(tls("tls-1"), msg("m1"));
        g.record_lost_events(5);

        let snap = g.snapshot();
        let m = snap.metrics();
        assert_eq!(m.process_count, 2); // test + shell (pid 50)
        assert_eq!(m.tls_session_count, 1);
        // Messages are recorded in both tls_to_messages and direct_process_messages;
        // the metrics function sums both without deduplication.
        assert_eq!(m.message_count, 2);
        assert_eq!(m.lost_event_count, 5);
    }

    /// TLS session bookkeeping must not grow without bound.
    ///
    /// `observe_tls` inserts into `tls_to_process` / `process_to_tls_sessions` /
    /// `live_tls_owners` and nothing ever removes them. A long-lived collector
    /// sees a new `ssl_ptr` per connection, so every closed connection leaves a
    /// permanent entry — the same shape as the `persisted_*_ids` leak.
    /// `MAX_PROCESSES` must hold even when every tracked process is alive.
    ///
    /// Both branches of `drop_one_process` require `!meta.is_alive`, so a host
    /// that keeps starting processes without ever reporting an exit grows the
    /// map without limit while the guard reports nothing wrong. A long-lived
    /// collector on a busy machine is exactly that shape.
    #[test]
    fn process_map_stays_bounded_when_every_process_is_alive() {
        let mut g = SignalGraph::new();
        let root = pid(1, 0);
        g.observe_exec(root, pid(0, 0), ProcessExecInfo::default(), None, 0);

        // More live processes than the cap allows.
        for index in 0..(MAX_PROCESSES + 500) {
            let child = pid(index as u32 + 1_000, index as u64);
            g.observe_exec(
                child,
                root,
                ProcessExecInfo::default(),
                None,
                index as u64 + 1,
            );
        }

        let size = g.snapshot().unbounded_map_sizes()["processes"]
            .as_u64()
            .unwrap_or(0);
        assert!(
            size <= MAX_PROCESSES as u64,
            "process map grew to {size} with every process alive (cap {MAX_PROCESSES})"
        );
    }

    #[test]
    /// `observe_tls` runs once per TLS event, and `enforce_tls_bound` used to
    /// rescan every live session twice per call (once for `max()`, once to
    /// collect expired ids). At 8k live sessions that is ~16k map probes per
    /// event: `perf` attributed ~50% of the mixed bench's CPU to `observe_tls`
    /// and `enforce_tls_bound`, with `__memcmp_avx2_movbe` alone at 16%.
    ///
    /// This test bounds the work by counting how many sessions one call is
    /// allowed to touch. It fails on the rescaling version and passes once the
    /// newest timestamp and the size counters are maintained incrementally.
    #[test]
    fn observe_tls_does_not_rescan_every_live_session() {
        use std::time::Instant;

        let mut g = SignalGraph::new();
        let proc = pid(100, 1);
        g.observe_exec(proc, pid(1, 0), ProcessExecInfo::default(), None, 0);

        // Fill to the live-session bound with monotonically increasing time so
        // nothing is expired and the TTL scan has the maximum amount to walk.
        for index in 0..MAX_LIVE_TLS_SESSIONS {
            g.observe_tls(proc, tls(&format!("fill-{index}")), index as u64 + 1);
        }

        // Time a batch of further observations. With per-call rescans this is
        // O(batch * live); with incremental bookkeeping it is O(batch).
        let batch = 2_000usize;
        let probes_before = g.tls_bound_probes;
        let start = Instant::now();
        for index in 0..batch {
            g.observe_tls(
                proc,
                tls(&format!("measure-{index}")),
                (MAX_LIVE_TLS_SESSIONS + index) as u64 + 1,
            );
        }
        let elapsed = start.elapsed();
        let probes = g.tls_bound_probes - probes_before;

        // The wall-clock bound is a smoke check only: this test runs alongside the
        // rest of the suite, so a loaded machine can exceed any fixed budget without
        // a regression (`observe_tls_does_not_rescan` failed under parallel load with
        // no code change). The real assertion is the deterministic probe counter:
        // with no expiry in this batch it must stay at zero, whereas a per-call
        // rescan would add `batch * MAX_LIVE_TLS_SESSIONS` probes.
        assert_eq!(
            probes, 0,
            "{batch} observe_tls calls over {MAX_LIVE_TLS_SESSIONS} live sessions probed \
             {probes} map entries; enforce_tls_bound is rescanning the whole map again"
        );
        assert!(
            elapsed.as_millis() < 2_000,
            "{batch} observe_tls calls took {elapsed:?} — far beyond any plausible \
             scheduling noise, so this is a real regression"
        );
    }

    /// Evicting the oldest session must not trigger a full-map rescan per drop.
    ///
    /// `tls_oldest_seen` is recomputed with `values().min()` when the evicted
    /// session *is* the cached oldest — which is exactly what FIFO eviction does
    /// every time. That turned each eviction into an O(live) pass, so sustained
    /// eviction was O(k*live). `perf record -e instructions` attributed 17.67% of
    /// the whole run to `drop_tls_session_inner`.
    ///
    /// The fix keeps a monotonically-increasing floor instead of an exact
    /// minimum: the floor only ever needs to be low enough to say "nothing can be
    /// expired", and it is refreshed by the TTL scan that already walks the map.
    #[test]
    fn evicting_the_oldest_session_does_not_rescan_the_map() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);
        g.observe_exec(proc, pid(1, 0), ProcessExecInfo::default(), None, 0);

        // Fill to the bound so further observations force FIFO eviction.
        for index in 0..MAX_LIVE_TLS_SESSIONS {
            g.observe_tls(proc, tls(&format!("fill-{index}")), index as u64 + 1);
        }
        let before = g.snapshot().metrics().tls_bound_probes;

        // Every one of these evicts the oldest session.
        for index in 0..2_000 {
            g.observe_tls(
                proc,
                tls(&format!("evict-{index}")),
                (MAX_LIVE_TLS_SESSIONS + index) as u64 + 1,
            );
        }
        let after = g.snapshot().metrics().tls_bound_probes;

        assert_eq!(
            after,
            before,
            "sustained FIFO eviction walked {} map entries over 2000 drops; the \
             oldest-timestamp cache must not be rebuilt per drop",
            after - before
        );
    }

    /// The TLS bound check must not walk the session map per event.
    ///
    /// Throughput cannot gate this: five identical runs measured 178k-209k ev/s
    /// (17% spread). `tls_bound_probes` counts the work exactly, so a regression
    /// to per-event rescans shows up as `probes ≈ calls × live` instead of
    /// `probes == 0`, regardless of machine load.
    #[test]
    fn enforce_tls_bound_does_not_walk_the_map_when_nothing_expires() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);
        g.observe_exec(proc, pid(1, 0), ProcessExecInfo::default(), None, 0);

        // Fill the live-session bound, all with timestamps inside the TTL.
        for index in 0..MAX_LIVE_TLS_SESSIONS {
            g.observe_tls(proc, tls(&format!("fresh-{index}")), index as u64 + 1);
        }

        // Observe more sessions, still inside the TTL window.
        let before = g.snapshot().metrics().tls_bound_probes;
        for index in 0..500 {
            g.observe_tls(
                proc,
                tls(&format!("more-{index}")),
                (MAX_LIVE_TLS_SESSIONS + index) as u64 + 1,
            );
        }
        let after = g.snapshot().metrics().tls_bound_probes;

        assert_eq!(
            after,
            before,
            "enforce_tls_bound walked {} map entries over 500 events with {} live \
             sessions and nothing expirable; it must skip the scan entirely",
            after - before,
            MAX_LIVE_TLS_SESSIONS
        );
    }

    fn tls_session_bookkeeping_is_bounded() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);
        g.observe_exec(proc, pid(1, 0), ProcessExecInfo::default(), None, 0);

        // Far more sessions than any eviction bound should tolerate.
        for index in 0..5_000 {
            g.observe_tls(proc, tls(&format!("tls-{index}")), index as u64 + 1);
        }

        let snap = g.snapshot();
        assert!(
            snap.metrics().tls_session_count <= MAX_LIVE_TLS_SESSIONS,
            "tls sessions grew to {} with no eviction (bound {MAX_LIVE_TLS_SESSIONS})",
            snap.metrics().tls_session_count
        );
        // `tls_participants` is keyed by the same sessions; bounding only
        // `tls_to_process` left it growing with total connections.
        let maps = snap.unbounded_map_sizes();
        let participants = maps["tls_participants"].as_u64().unwrap_or(0);
        assert!(
            participants <= MAX_LIVE_TLS_SESSIONS as u64,
            "tls_participants grew to {participants} with no eviction \
             (bound {MAX_LIVE_TLS_SESSIONS})"
        );
    }

    #[test]
    fn test_eviction_removes_dead_processes() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);

        g.observe_exec(
            proc,
            pid(1, 0),
            ProcessExecInfo {
                comm: "short_lived".into(),
                ..Default::default()
            },
            None,
            0,
        );
        g.observe_exit(proc, 0, 1000);

        // Evict with time well past TTL
        g.evict_expired(1000 + PROCESS_TTL_NS + 1);

        let snap = g.snapshot();
        assert_eq!(snap.get_process(100, 1), None);
    }

    #[test]
    fn test_no_eviction_for_living_processes() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);

        g.observe_exec(
            proc,
            pid(1, 0),
            ProcessExecInfo {
                comm: "alive".into(),
                ..Default::default()
            },
            None,
            0,
        );

        g.evict_expired(PROCESS_TTL_NS + 1);

        let snap = g.snapshot();
        assert!(snap.get_process(100, 1).is_some());
    }

    #[test]
    fn tls_reverse_index_tracks_owner_and_moves_on_collision() {
        let first = ProcessId::new(42, 1000);
        let second = ProcessId::new(43, 2000);
        let session = TlsSessionId::from("tls-shared");
        let mut graph = SignalGraph::new();
        graph.observe_tls(first, session.clone(), 10);
        assert_eq!(
            graph.snapshot().tls_sessions_for_process(first),
            vec![session.clone()]
        );
        assert!(graph.snapshot().tls_sessions_for_process(second).is_empty());

        // A collision moves ownership; the old owner's reverse index must not
        // keep a stale session (otherwise tls_sessions_for_process lies).
        graph.observe_tls(second, session.clone(), 11);
        assert!(graph.snapshot().tls_sessions_for_process(first).is_empty());
        assert_eq!(
            graph.snapshot().tls_sessions_for_process(second),
            vec![session]
        );
    }

    #[test]
    fn test_tls_sessions_for_process() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);

        g.observe_tls(proc, tls("sess-1"), 1);
        g.observe_tls(proc, tls("sess-2"), 2);

        let snap = g.snapshot();
        let sessions = snap.tls_sessions_for_process(proc);
        assert_eq!(sessions.len(), 2);
    }

    #[test]
    fn test_process_for_thread() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);
        // Manually set thread mapping (normally done by eBPF layer)
        g.observe_thread(42, proc);

        let snap = g.snapshot();
        assert_eq!(snap.process_for_thread(42), Some(proc));
        assert_eq!(snap.process_for_thread(99), None);
    }

    #[test]
    fn test_default_creates_empty_graph() {
        let g = SignalGraph::default();
        assert_eq!(g.snapshot().metrics().process_count, 0);
    }

    #[test]
    fn test_pgid_is_stored() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);

        g.observe_exec(
            proc,
            pid(1, 0),
            ProcessExecInfo {
                comm: "shell".into(),
                ..Default::default()
            },
            Some(42),
            1000,
        );

        let snap = g.snapshot();
        assert_eq!(snap.get_process(100, 1).unwrap().pgid, Some(42));
    }

    #[test]
    fn lineage_survives_process_exit_for_batch_attribution() {
        // Phase 2 replays the run after the hook processes are gone. The parent
        // map is pruned on exit; the lineage memory must keep the chain so an
        // egress from an exited `make → sh → python` hook is still attributable.
        let mut graph = SignalGraph::new();
        let runner = pid(200, 1);
        let hook = pid(201, 2);
        graph.observe_exec(
            runner,
            pid(0, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            Some(7),
            10,
        );
        graph.observe_exec(
            hook,
            runner,
            ProcessExecInfo {
                comm: "python3".into(),
                ..Default::default()
            },
            Some(7),
            20,
        );
        graph.observe_exit(hook, 0, 30);
        graph.observe_exit(runner, 0, 40);
        graph.evict_expired(u64::MAX / 2);

        let snapshot = graph.snapshot();
        assert!(
            snapshot.can_correlate(runner, hook),
            "lineage attribution must survive process exit for phase-2 replay"
        );
    }

    // ── ADR-0027 M2b: O(1) COW snapshots ───────────────────────────────

    fn exec_info(comm: &str) -> ProcessExecInfo {
        ProcessExecInfo {
            comm: comm.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn snapshot_is_an_arc_clone_while_no_mutation_happens() {
        let mut g = SignalGraph::new();
        g.observe_exec(pid(100, 1), pid(50, 0), exec_info("node"), None, 1);
        let first = g.snapshot();
        let second = g.snapshot();
        assert!(
            Arc::ptr_eq(&first, &second),
            "snapshot() must return the same immutable state Arc"
        );
        assert_eq!(Arc::strong_count(&g.state), 3);
    }

    #[test]
    fn old_snapshot_is_isolated_from_later_mutations() {
        let mut g = SignalGraph::new();
        let proc = pid(100, 1);
        g.observe_exec(proc, pid(50, 0), exec_info("node"), None, 1);
        let old = g.snapshot();

        g.observe_exec(pid(200, 2), pid(100, 1), exec_info("worker"), None, 2);
        g.observe_tls(proc, tls("tls-old-iso"), 3);
        g.observe_message_via_tls(tls("tls-old-iso"), msg("msg-old-iso"));
        g.record_lost_events(7);

        // The old snapshot is frozen: no new process/message/loss count.
        assert_eq!(old.metrics().process_count, 2);
        assert_eq!(old.metrics().tls_session_count, 0);
        assert_eq!(old.metrics().message_count, 0);
        assert_eq!(old.metrics().lost_event_count, 0);
        assert!(old.get_process(200, 2).is_none());
        assert_eq!(old.get_children(proc), &[]);

        // The new snapshot sees the mutations and is a different Arc.
        let new = g.snapshot();
        assert!(!Arc::ptr_eq(&old, &new));
        assert_eq!(new.metrics().process_count, 3);
        assert_eq!(new.metrics().tls_session_count, 1);
        // Recorded in both tls_to_messages and the bound process's direct map,
        // matching the pre-M2b sum-of-both-maps metric definition.
        assert_eq!(new.metrics().message_count, 2);
        assert_eq!(new.metrics().lost_event_count, 7);
        assert_eq!(new.get_children(proc), &[pid(200, 2)]);
    }

    #[test]
    fn unique_owner_mutation_reuses_the_same_state_allocation() {
        let mut g = SignalGraph::new();
        g.observe_exec(pid(100, 1), pid(50, 0), exec_info("node"), None, 1);
        let before = Arc::as_ptr(&g.state);
        g.observe_exec(pid(200, 2), pid(100, 1), exec_info("worker"), None, 2);
        assert_eq!(
            before,
            Arc::as_ptr(&g.state),
            "no snapshot is alive, so Arc::make_mut must mutate in place"
        );

        // A live snapshot forces exactly one copy-on-write, then the old and
        // new views diverge as expected.
        let held = g.snapshot();
        let held_ptr = Arc::as_ptr(&g.state);
        g.observe_exit(pid(200, 2), 0, 3);
        assert_ne!(held_ptr, Arc::as_ptr(&g.state), "held snapshot forces COW");
        assert!(held.get_process(200, 2).is_some_and(|meta| meta.is_alive));
        assert!(!g.snapshot().get_process(200, 2).unwrap().is_alive);
    }

    #[test]
    fn dropping_snapshots_releases_the_arc_so_state_is_unique_again() {
        let mut g = SignalGraph::new();
        g.observe_exec(pid(100, 1), pid(50, 0), exec_info("node"), None, 1);
        let snapshot = g.snapshot();
        assert_eq!(Arc::strong_count(&g.state), 2);
        drop(snapshot);
        assert_eq!(Arc::strong_count(&g.state), 1, "no snapshot retention");
    }

    #[test]
    fn lineage_memory_is_preserved_in_the_snapshot_after_eviction() {
        let mut g = SignalGraph::new();
        let child = pid(100, 1);
        let parent = pid(50, 0);
        g.observe_exec(child, parent, exec_info("make"), None, 1);
        g.observe_exit(child, 0, 2);
        // Evict the exited child: the live edge is dropped but phase-2 replay
        // still needs its ancestry from the bounded lineage memory.
        g.evict_expired(PROCESS_TTL_NS + 10);
        assert!(g.live_parents.is_empty(), "live edge is gone");
        let snapshot = g.snapshot();
        assert_eq!(snapshot.get_parent(child), Some(parent));
        assert!(
            snapshot
                .get_process(child.pid, child.start_time_ns)
                .is_none()
        );
    }

    #[test]
    fn reparenting_keeps_child_map_and_snapshot_consistent() {
        let mut g = SignalGraph::new();
        let child = pid(100, 1);
        let first = pid(50, 0);
        let second = pid(60, 0);
        g.observe_exec(child, first, exec_info("node"), None, 1);
        g.observe_exec(child, second, exec_info("node"), None, 2);
        let snapshot = g.snapshot();
        assert_eq!(snapshot.get_parent(child), Some(second));
        assert!(snapshot.get_children(first).is_empty());
        assert_eq!(snapshot.get_children(second), &[child]);
    }

    #[test]
    fn canonical_row_order_is_maintained_without_snapshot_sorting() {
        let mut g = SignalGraph::new();
        let low = pid(10, 1);
        let high = pid(20, 2);
        g.observe_message_conversation(high, msg("m-b"), "conv-b");
        g.observe_message_conversation(low, msg("m-a"), "conv-a");
        g.observe_message_conversation(low, msg("m-a"), "conv-a"); // duplicate
        let native = NativeToolCallRef {
            format: crate::responsibility::types::NativeToolCallFormat::Anthropic,
            id: "toolu-1".into(),
        };
        g.observe_native_tool_call(high, msg("m-b"), native.clone(), None);
        g.observe_native_tool_call(low, msg("m-a"), native.clone(), None);
        g.observe_native_tool_call(low, msg("m-a"), native.clone(), None); // duplicate
        let snapshot = g.snapshot();
        let conversations = snapshot.message_conversations();
        assert_eq!(conversations.len(), 2);
        assert_eq!(conversations[0].process_id, low);
        assert_eq!(conversations[1].process_id, high);
        let observations = snapshot.native_tool_call_observations();
        assert_eq!(observations.len(), 2);
        assert_eq!(observations[0].process_id, low);
        assert_eq!(observations[1].process_id, high);
    }

    /// ADR-0046: a non-TLS channel is recorded and bounded like TLS.
    #[test]
    fn observe_channel_records_participants_append_only() {
        use crate::responsibility::types::{ChannelId, ChannelKind};
        let mut graph = SignalGraph::new();
        let a = pid(900, 10);
        let b = pid(901, 20);
        let channel = ChannelId::unix(ChannelKind::UnixStream, 555111, None);
        graph.observe_channel(a, channel.clone(), 100);
        graph.observe_channel(b, channel.clone(), 200);
        // Re-observing must not duplicate a participant.
        graph.observe_channel(a, channel.clone(), 300);

        let snap = graph.snapshot();
        let participants = snap
            .channel_participants
            .get(&channel)
            .expect("the channel must be recorded");
        assert_eq!(
            participants.len(),
            2,
            "append-only, no duplicates: {participants:?}"
        );
        assert!(participants.contains(&a) && participants.contains(&b));
        // And it is NOT smuggled into the TLS maps: the two notions stay apart.
        assert!(snap.tls_sessions_for_process(a).is_empty());
    }

    #[test]
    fn observe_channel_keeps_the_map_bounded() {
        use crate::responsibility::types::{ChannelId, ChannelKind};
        let mut graph = SignalGraph::new();
        let process = pid(902, 10);
        for inode in 0..(MAX_LIVE_CHANNELS + 32) {
            graph.observe_channel(
                process,
                ChannelId::unix(ChannelKind::UnixStream, inode as u64, None),
                inode as u64,
            );
        }
        let snap = graph.snapshot();
        assert!(
            snap.channel_participants.len() <= MAX_LIVE_CHANNELS,
            "the channel map must stay bounded, got {}",
            snap.channel_participants.len()
        );
    }
}
