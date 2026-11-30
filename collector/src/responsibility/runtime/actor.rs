// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Off-hot-path attribution actor (ADR-0027 M2a).
//!
//! `AttributionActor` owns a `WamCersKernel` on a dedicated worker thread and
//! ingests typed `WamFact` evidence without ever blocking the capture path:
//!
//! ```text
//! producer (capture/route hot path) ──try_push──▶ bounded priority inbox
//!                                                      │ condvar
//!                                     dedicated worker │ WamCersKernel.ingest
//!                                                      ▼
//!                                   RwLock<Option<Arc<PublishedSnapshot>>>
//!                                                      │ read lock (no worker wait)
//!                                                   readers
//! ```
//!
//! # Contract
//!
//! * **Producer never blocks.** `ingest` uses `try_push`; when the bounded
//!   inbox is full it applies an explicit policy (see below) and returns. It
//!   never waits for the worker, a mutex held by the worker, or capacity.
//! * **Reader never blocks on the worker.** `snapshot` takes a short
//!   `std::sync::RwLock` read lock and clones an `Arc`; it never waits for
//!   kernel computation or publication.
//! * **Overload policy** (when full, by `FactKind` priority):
//!   `ContentIngress` = low, `Proposal` = medium, `Dispatch`/`OsEffect`/
//!   `CrossAgentPropagation` = high.
//!   * an identical `(claim_key, fact_id)` already queued coalesces (`coalesced`);
//!   * a higher-priority fact evicts the oldest strictly lower-priority queued fact (`dropped_low_priority`);
//!   * otherwise the incoming fact is dropped (`dropped_overload` for medium/high, `dropped_low_priority` for low).
//!
//!   Duplicate/priority decisions never change the kernel's semantics: the
//!   worker still uses the kernel's claim-scoped dedupe and witness gates.
//! * **Coalesced publication.** The worker publishes one immutable
//!   `Arc<PublishedSnapshot>` per drained batch (and on flush/close), not per
//!   fact, so readers get a consistent prefix without O(n²) publishing.
//! * **Idempotent close.** The first `close_at(watermark)` wins; later calls
//!   return the same frozen watermark and the same `KernelClose`. Facts after
//!   close are rejected (`Closed`), never applied.
//! * **Panic isolation.** The worker body is wrapped in `catch_unwind`. A
//!   worker panic marks the actor errored, keeps the last published snapshot
//!   readable, closes the inbox, and never unwinds into a producer.
//!
//! # Wiring
//!
//! `runtime/runtime.rs` owns one actor per run: `ingest_wam_fact` pushes typed
//! facts after the identity/evidence layers assign ids, triggers call
//! `flush_actor_and_wait`, and finalize reads `last_close()` for persistence.
//! `/api/runs/:run/wam` and `/cers` read published snapshots under a short read
//! lock instead of recomputing inside the request. `tests/attribution_actor.rs`
//! keeps the shadow comparison with a directly driven kernel.

use crate::responsibility::kernel::{
    AttributionKernel, KernelClose, KernelSnapshot, WamCersKernel, Watermark,
};
use crate::responsibility::wam::{CaptureProfile, FactKind, WamFact, WamPolicy};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const ACTOR_THREAD_NAME: &str = "attribution-actor";
pub const ACTOR_SCHEMA: &str = "mtl-attribution-actor/1";

// ── Public read models ────────────────────────────────────────────────────

/// Publication-priority of a fact when the bounded inbox is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FactPriority {
    Low,
    Medium,
    High,
}

pub fn priority_for(kind: FactKind) -> FactPriority {
    match kind {
        FactKind::ContentIngress => FactPriority::Low,
        FactKind::Proposal => FactPriority::Medium,
        FactKind::Dispatch | FactKind::OsEffect | FactKind::CrossAgentPropagation => {
            FactPriority::High
        }
    }
}

/// Producer result. Every variant returns immediately; `Closed` means the actor
/// is closed or errored and the fact was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushOutcome {
    Queued,
    CoalescedDuplicate,
    EvictedLowPriority,
    DroppedLowPriority,
    DroppedOverload,
    Closed,
    Rejected,
}

impl PushOutcome {
    pub fn is_queued(self) -> bool {
        matches!(self, PushOutcome::Queued)
    }
}

/// Monotone actor metrics. `lag = received - applied` includes facts still
/// queued and facts dropped/coalesced because that is the honest publication
/// lag budget; queue/drop counters explain the difference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActorMetrics {
    pub received: u64,
    pub applied: u64,
    pub duplicate: u64,
    pub before_watermark: u64,
    pub rejected: u64,
    pub coalesced: u64,
    pub dropped_low_priority: u64,
    pub dropped_overload: u64,
    pub published: u64,
    pub worker_panics: u64,
    pub queue_depth: u64,
    pub max_queue_depth: u64,
    pub lag: u64,
    pub closed: bool,
}

/// One immutable publication. Readers hold an `Arc` and never touch the worker
/// or the inbox.
#[derive(Debug)]
pub struct PublishedSnapshot {
    pub schema: String,
    pub sequence: u64,
    pub kernel: Arc<KernelSnapshot>,
    pub watermark: Watermark,
    pub closed: bool,
    pub close: Option<Arc<KernelClose>>,
    pub metrics: ActorMetrics,
    pub published_at: Instant,
}

/// Worker failure captured by `catch_unwind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorError {
    pub message: String,
}

/// First-wins close ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseRequest {
    pub watermark: Watermark,
    pub already_requested: bool,
}

// ── Configuration ────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ActorConfig {
    pub run_id: String,
    /// Bounded inbox capacity (facts). Minimum 1.
    pub capacity: usize,
    /// Publish once per drained batch of at most this many facts.
    pub publish_batch: usize,
    /// Minimum wall-clock spacing between publications. A full kernel
    /// snapshot clones every retained fact and rebuilds every assessment;
    /// publishing after every 64-fact batch made a 1M-fact run produce
    /// thousands of snapshots. The reader/trigger boundary can still force a
    /// flush; this only bounds unsolicited publication.
    pub publish_interval_ms: u64,
    pub capture: CaptureProfile,
    pub policy: WamPolicy,
    /// Optional S2 authority snapshot supplied by an authenticated runtime.
    /// Without it the kernel stays review-only and records
    /// `AuthoritySnapshotMissing`.
    pub authority: Option<crate::responsibility::wam::AuthoritySnapshot>,
}

impl ActorConfig {
    pub fn new(run_id: impl Into<String>) -> Self {
        Self {
            run_id: run_id.into(),
            capacity: 1024,
            publish_batch: 64,
            publish_interval_ms: 500,
            capture: CaptureProfile::default(),
            policy: WamPolicy::default(),
            authority: None,
        }
    }

    pub fn with_capacity(mut self, capacity: usize) -> Self {
        self.capacity = capacity.max(1);
        self
    }

    pub fn with_publish_batch(mut self, publish_batch: usize) -> Self {
        self.publish_batch = publish_batch.max(1);
        self
    }

    pub fn with_publish_interval_ms(mut self, publish_interval_ms: u64) -> Self {
        self.publish_interval_ms = publish_interval_ms;
        self
    }

    pub fn with_capture(mut self, capture: CaptureProfile) -> Self {
        self.capture = capture;
        self
    }

    pub fn with_policy(mut self, policy: WamPolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn with_authority(
        mut self,
        authority: crate::responsibility::wam::AuthoritySnapshot,
    ) -> Self {
        self.authority = Some(authority);
        self
    }
}

// ── Actor handle ─────────────────────────────────────────────────────────

pub struct AttributionActor {
    shared: Arc<ActorShared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl AttributionActor {
    /// Spawn the dedicated worker. No async runtime or extra dependency is
    /// used: the kernel is CPU-bound and stays off the async executor.
    pub fn spawn(config: ActorConfig) -> Self {
        let capacity = config.capacity.max(1);
        let publish_batch = config.publish_batch.max(1);
        let publish_interval_ms = config.publish_interval_ms.max(1);
        let shared = Arc::new(ActorShared::new(capacity, publish_batch, config.capture));
        let mut kernel =
            WamCersKernel::new(config.run_id.clone(), config.capture, config.policy.clone());
        if let Some(authority) = config.authority.clone() {
            kernel = kernel.with_authority(authority);
        }
        let worker_shared = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name(ACTOR_THREAD_NAME.to_string())
            .spawn(move || {
                let result = panic::catch_unwind(AssertUnwindSafe(|| {
                    worker_loop(Arc::clone(&worker_shared), kernel, publish_interval_ms);
                }));
                if let Err(payload) = result {
                    worker_shared.record_panic(payload);
                }
            })
            .expect("spawn attribution actor worker");
        Self {
            shared,
            worker: Mutex::new(Some(handle)),
        }
    }

    /// Non-blocking producer entry point. Returns immediately in every case.
    pub fn ingest(&self, fact: WamFact) -> PushOutcome {
        self.shared.push(fact)
    }

    /// Non-blocking batch convenience wrapper (still one try-push per fact).
    pub fn ingest_facts(&self, facts: impl IntoIterator<Item = WamFact>) -> Vec<PushOutcome> {
        facts.into_iter().map(|fact| self.ingest(fact)).collect()
    }

    /// Request publication of the current prefix even if the batch is not full.
    pub fn flush(&self) {
        self.shared.request_flush();
    }

    /// Last published immutable snapshot. Short `RwLock` read + `Arc` clone; it
    /// never waits for the worker or the inbox.
    pub fn snapshot(&self) -> Option<Arc<PublishedSnapshot>> {
        self.shared
            .published
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(Arc::clone))
    }

    /// Update the capture profile used by future publications/close. The
    /// profile is monotone in practice (sources do not disappear), but the
    /// worker applies the latest value so CERS sees late SSL/process sources.
    pub fn update_capture(&self, capture: CaptureProfile) {
        if let Ok(mut guard) = self.shared.capture.lock() {
            *guard = capture;
        }
    }

    pub fn latest_kernel_snapshot(&self) -> Option<Arc<KernelSnapshot>> {
        self.snapshot()
            .map(|published| Arc::clone(&published.kernel))
    }

    pub fn watermark(&self) -> Option<Watermark> {
        self.snapshot().map(|published| published.watermark)
    }

    /// Current counters. Takes a short inbox lock for `queue_depth`, never the
    /// publication lock's writer side.
    pub fn metrics(&self) -> ActorMetrics {
        self.shared.metrics()
    }

    /// Close at the latest applied watermark, forcing one publication first.
    ///
    /// Reading only `watermark()` could close *behind* facts that the worker
    /// had already applied but not yet published (publication is interval
    /// throttled). Flush + bounded wait makes the close watermark complete.
    pub fn close(&self) -> CloseRequest {
        self.close_with_truncated_effects(HashSet::new())
    }

    pub(crate) fn close_with_truncated_effects(
        &self,
        truncated_effects: HashSet<String>,
    ) -> CloseRequest {
        let applied = self.metrics().applied;
        self.flush();
        let deadline = Instant::now() + Duration::from_millis(1_000);
        while self
            .snapshot()
            .map(|published| published.watermark.revision.0)
            .unwrap_or(0)
            < applied
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.shared
            .request_close(self.watermark().unwrap_or_default(), truncated_effects)
    }

    /// First-wins idempotent close. Later calls return the original watermark.
    pub fn close_at(&self, watermark: Watermark) -> CloseRequest {
        self.shared.request_close(watermark, HashSet::new())
    }

    pub fn last_close(&self) -> Option<Arc<KernelClose>> {
        self.shared
            .last_close
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(Arc::clone))
    }

    /// Wait (bounded) for the worker to finish close or fail. Shutdown/tests
    /// only — the hot path never calls this.
    pub fn wait_closed(&self, timeout: Duration) -> Option<Arc<KernelClose>> {
        self.shared.wait_done(timeout);
        if self.shared.is_done()
            && let Ok(mut guard) = self.worker.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
        self.last_close()
    }

    pub fn is_closed(&self) -> bool {
        self.shared.is_done() && !self.shared.is_errored()
    }

    pub fn is_errored(&self) -> bool {
        self.shared.is_errored()
    }

    pub fn error(&self) -> Option<ActorError> {
        self.shared
            .error
            .read()
            .ok()
            .and_then(|guard| guard.clone())
    }

    /// Test-only seam: stall the worker so tests can fill the bounded inbox
    /// and prove producers/readers never block. Not used in production.
    #[doc(hidden)]
    pub fn stall_worker_for_test(&self, duration: Duration) {
        self.shared.stall_worker(duration);
    }

    /// Test-only seam: make the next worker iteration panic so the integration
    /// test can prove panic isolation. Not used in production.
    #[doc(hidden)]
    pub fn panic_worker_for_test(&self) {
        self.shared.panic_requested.store(true, Ordering::SeqCst);
        self.shared.inbox.notify_worker();
    }

    /// Test-only seam: true while the worker is inside an injected stall.
    #[doc(hidden)]
    pub fn worker_is_stalled_for_test(&self) -> bool {
        self.shared.stalled.load(Ordering::SeqCst)
    }
}

impl Drop for AttributionActor {
    fn drop(&mut self) {
        // Never join on the hot path: just stop intake and let the dedicated
        // worker publish/close in the background.
        self.shared.inbox.close();
        self.shared
            .request_close(self.watermark().unwrap_or_default(), HashSet::new());
    }
}

// ── Shared state ─────────────────────────────────────────────────────────

struct ActorShared {
    inbox: Inbox,
    published: RwLock<Option<Arc<PublishedSnapshot>>>,
    last_close: RwLock<Option<Arc<KernelClose>>>,
    counters: ActorCounters,
    close_requested: AtomicBool,
    close_input: Mutex<Option<CloseInput>>,
    /// Live capture profile. Sources appear over time; freezing this at spawn
    /// made CERS abstain with `transport_capture_missing` when the first WAM
    /// fact arrived before the SSL source was observed.
    capture: Mutex<CaptureProfile>,
    flush_requested: AtomicBool,
    panic_requested: AtomicBool,
    stall_until: Mutex<Option<Instant>>,
    stalled: AtomicBool,
    error: RwLock<Option<ActorError>>,
    done: Mutex<bool>,
    done_cv: Condvar,
}

struct CloseInput {
    watermark: Watermark,
    truncated_effects: HashSet<String>,
}

impl ActorShared {
    fn new(capacity: usize, publish_batch: usize, capture: CaptureProfile) -> Self {
        Self {
            inbox: Inbox::new(capacity, publish_batch),
            published: RwLock::new(None),
            last_close: RwLock::new(None),
            counters: ActorCounters::default(),
            close_requested: AtomicBool::new(false),
            close_input: Mutex::new(None),
            capture: Mutex::new(capture),
            flush_requested: AtomicBool::new(false),
            panic_requested: AtomicBool::new(false),
            stall_until: Mutex::new(None),
            stalled: AtomicBool::new(false),
            error: RwLock::new(None),
            done: Mutex::new(false),
            done_cv: Condvar::new(),
        }
    }

    fn push(&self, fact: WamFact) -> PushOutcome {
        self.counters.received.fetch_add(1, Ordering::Relaxed);
        if fact.fact_id.is_empty() || fact.claim_key.is_empty() {
            self.counters.rejected.fetch_add(1, Ordering::Relaxed);
            return PushOutcome::Rejected;
        }
        if self.is_errored() || self.inbox.is_closed() {
            self.counters.rejected.fetch_add(1, Ordering::Relaxed);
            return PushOutcome::Closed;
        }
        let outcome = self.inbox.try_push(fact);
        match outcome {
            PushOutcome::CoalescedDuplicate => {
                self.counters.coalesced.fetch_add(1, Ordering::Relaxed);
            }
            PushOutcome::EvictedLowPriority => {
                self.counters
                    .dropped_low_priority
                    .fetch_add(1, Ordering::Relaxed);
            }
            PushOutcome::DroppedLowPriority => {
                self.counters
                    .dropped_low_priority
                    .fetch_add(1, Ordering::Relaxed);
            }
            PushOutcome::DroppedOverload => {
                self.counters
                    .dropped_overload
                    .fetch_add(1, Ordering::Relaxed);
            }
            PushOutcome::Queued | PushOutcome::Closed | PushOutcome::Rejected => {}
        }
        outcome
    }

    fn metrics(&self) -> ActorMetrics {
        let (queue_depth, max_queue_depth, closed) = self.inbox.depth_and_closed();
        let received = self.counters.received.load(Ordering::Relaxed);
        let applied = self.counters.applied.load(Ordering::Relaxed);
        ActorMetrics {
            received,
            applied,
            duplicate: self.counters.duplicate.load(Ordering::Relaxed),
            before_watermark: self.counters.before_watermark.load(Ordering::Relaxed),
            rejected: self.counters.rejected.load(Ordering::Relaxed),
            coalesced: self.counters.coalesced.load(Ordering::Relaxed),
            dropped_low_priority: self.counters.dropped_low_priority.load(Ordering::Relaxed),
            dropped_overload: self.counters.dropped_overload.load(Ordering::Relaxed),
            published: self.counters.published.load(Ordering::Relaxed),
            worker_panics: self.counters.worker_panics.load(Ordering::Relaxed),
            queue_depth,
            max_queue_depth,
            lag: received.saturating_sub(applied),
            closed,
        }
    }

    fn request_flush(&self) {
        self.flush_requested.store(true, Ordering::SeqCst);
        self.inbox.notify_worker();
    }

    fn take_flush(&self) -> bool {
        self.flush_requested.swap(false, Ordering::SeqCst)
    }

    fn request_close(
        &self,
        watermark: Watermark,
        truncated_effects: HashSet<String>,
    ) -> CloseRequest {
        let mut stored = self
            .close_input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let already_requested = self.close_requested.swap(true, Ordering::SeqCst);
        let input = stored.get_or_insert(CloseInput {
            watermark,
            truncated_effects,
        });
        let watermark = input.watermark;
        drop(stored);
        self.inbox.close();
        self.inbox.notify_worker();
        CloseRequest {
            watermark,
            already_requested,
        }
    }

    fn wait_done(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut done = self
            .done
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while !*done {
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            let (guard, _) = self
                .done_cv
                .wait_timeout(done, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            done = guard;
        }
    }

    fn mark_done(&self) {
        let mut done = self
            .done
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *done = true;
        self.done_cv.notify_all();
    }

    fn is_done(&self) -> bool {
        *self
            .done
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn is_errored(&self) -> bool {
        self.error
            .read()
            .map(|guard| guard.is_some())
            .unwrap_or(true)
    }

    fn set_error(&self, message: String) {
        if let Ok(mut guard) = self.error.write() {
            *guard = Some(ActorError { message });
        }
    }

    fn record_panic(&self, payload: Box<dyn std::any::Any + Send>) {
        let message = if let Some(message) = payload.downcast_ref::<&str>() {
            (*message).to_string()
        } else if let Some(message) = payload.downcast_ref::<String>() {
            message.clone()
        } else {
            "attribution actor worker panicked".to_string()
        };
        self.counters.worker_panics.fetch_add(1, Ordering::Relaxed);
        self.set_error(message);
        self.inbox.close();
        self.mark_done();
    }

    fn stall_worker(&self, duration: Duration) {
        let until = Instant::now() + duration;
        if let Ok(mut guard) = self.stall_until.lock() {
            *guard = Some(until);
        }
        self.inbox.notify_worker();
    }

    /// Returns how long the worker should still sleep (test seam only).
    fn remaining_stall(&self) -> Option<Duration> {
        let mut guard = self.stall_until.lock().ok()?;
        let until = (*guard)?;
        let now = Instant::now();
        if now >= until {
            *guard = None;
            return None;
        }
        Some(until - now)
    }
}

#[derive(Default)]
struct ActorCounters {
    received: AtomicU64,
    applied: AtomicU64,
    duplicate: AtomicU64,
    before_watermark: AtomicU64,
    rejected: AtomicU64,
    coalesced: AtomicU64,
    dropped_low_priority: AtomicU64,
    dropped_overload: AtomicU64,
    published: AtomicU64,
    worker_panics: AtomicU64,
}

// ── Bounded priority inbox ───────────────────────────────────────────────

struct InboxState {
    queue: VecDeque<WamFact>,
    closed: bool,
    max_depth: u64,
}

struct Inbox {
    state: Mutex<InboxState>,
    available: Condvar,
    capacity: usize,
    publish_batch: usize,
}

impl Inbox {
    fn new(capacity: usize, publish_batch: usize) -> Self {
        Self {
            state: Mutex::new(InboxState {
                queue: VecDeque::with_capacity(capacity),
                closed: false,
                max_depth: 0,
            }),
            available: Condvar::new(),
            capacity,
            publish_batch,
        }
    }

    /// Push without ever waiting for capacity or the worker.
    fn try_push(&self, fact: WamFact) -> PushOutcome {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.closed {
            return PushOutcome::Closed;
        }
        if state.queue.len() < self.capacity {
            state.queue.push_back(fact);
            state.max_depth = state.max_depth.max(state.queue.len() as u64);
            drop(state);
            self.available.notify_one();
            return PushOutcome::Queued;
        }
        // 1) Coalesce an identical witness already waiting.
        if state
            .queue
            .iter()
            .any(|queued| queued.claim_key == fact.claim_key && queued.fact_id == fact.fact_id)
        {
            return PushOutcome::CoalescedDuplicate;
        }
        // 2) Higher priority evicts the oldest strictly lower-priority fact.
        let incoming = priority_for(fact.kind);
        if let Some(position) = state
            .queue
            .iter()
            .position(|queued| priority_for(queued.kind) < incoming)
        {
            state.queue.remove(position);
            state.queue.push_back(fact);
            state.max_depth = state.max_depth.max(state.queue.len() as u64);
            drop(state);
            self.available.notify_one();
            return PushOutcome::EvictedLowPriority;
        }
        // 3) Drop, distinguishing low-priority compression from overload.
        if incoming == FactPriority::Low {
            PushOutcome::DroppedLowPriority
        } else {
            PushOutcome::DroppedOverload
        }
    }

    fn pop_batch(&self) -> Option<Vec<WamFact>> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.queue.is_empty() {
            let take = state.queue.len().min(self.publish_batch);
            return Some(state.queue.drain(..take).collect::<Vec<_>>());
        }
        if state.closed {
            return None;
        }
        let (guard, _) = self
            .available
            .wait_timeout(state, Duration::from_millis(20))
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state = guard;
        if !state.queue.is_empty() {
            let take = state.queue.len().min(self.publish_batch);
            return Some(state.queue.drain(..take).collect::<Vec<_>>());
        }
        // Timeout: return to the worker loop so stall/panic/flush/close
        // controls are observed even when the inbox is empty.
        None
    }

    fn close(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.closed = true;
        drop(state);
        self.available.notify_all();
    }

    fn notify_worker(&self) {
        self.available.notify_all();
    }

    fn is_closed(&self) -> bool {
        self.state.lock().map(|state| state.closed).unwrap_or(true)
    }

    fn is_empty(&self) -> bool {
        self.state
            .lock()
            .map(|state| state.queue.is_empty())
            .unwrap_or(true)
    }

    fn depth_and_closed(&self) -> (u64, u64, bool) {
        self.state
            .lock()
            .map(|state| (state.queue.len() as u64, state.max_depth, state.closed))
            .unwrap_or((0, 0, true))
    }
}

// ── Worker ───────────────────────────────────────────────────────────────

fn worker_loop(shared: Arc<ActorShared>, mut kernel: WamCersKernel, publish_interval_ms: u64) {
    let mut sequence = 0u64;
    let publish_interval = Duration::from_millis(publish_interval_ms.max(1));
    let mut last_publish = Instant::now();
    let mut dirty = false;
    loop {
        if let Ok(capture) = shared.capture.lock() {
            kernel.set_capture(*capture);
        }
        if shared.panic_requested.swap(false, Ordering::SeqCst) {
            panic!("attribution actor injected worker panic");
        }
        if let Some(remaining) = shared.remaining_stall() {
            shared.stalled.store(true, Ordering::SeqCst);
            std::thread::sleep(remaining);
            shared.stalled.store(false, Ordering::SeqCst);
            continue;
        }
        if shared.close_requested.load(Ordering::SeqCst) && shared.inbox.is_empty() {
            close_and_publish(&shared, &mut kernel, &mut sequence);
            return;
        }
        match shared.inbox.pop_batch() {
            Some(batch) => {
                for fact in batch {
                    apply(&shared, &mut kernel, fact);
                }
                // Do not snapshot after every 64-fact batch: `snapshot()`
                // clones every retained fact and rebuilds every assessment.
                // Publish on the wall-clock interval, on explicit flush, and
                // on close; each of those still guarantees a complete view.
                dirty = true;
                if last_publish.elapsed() >= publish_interval {
                    publish(&shared, &kernel, &mut sequence, false, None);
                    last_publish = Instant::now();
                    dirty = false;
                }
            }
            None => {
                if shared.close_requested.load(Ordering::SeqCst) {
                    close_and_publish(&shared, &mut kernel, &mut sequence);
                    return;
                }
                if shared.inbox.is_closed() {
                    // Producer handle dropped without an explicit close.
                    close_and_publish(&shared, &mut kernel, &mut sequence);
                    return;
                }
                if shared.take_flush() {
                    publish(&shared, &kernel, &mut sequence, false, None);
                    last_publish = Instant::now();
                    dirty = false;
                } else if dirty {
                    let remaining = publish_interval.saturating_sub(last_publish.elapsed());
                    if !remaining.is_zero() {
                        std::thread::sleep(remaining);
                    }
                    publish(&shared, &kernel, &mut sequence, false, None);
                    last_publish = Instant::now();
                    dirty = false;
                }
            }
        }
    }
}

fn apply(shared: &Arc<ActorShared>, kernel: &mut WamCersKernel, fact: WamFact) {
    match kernel.ingest(fact) {
        crate::responsibility::kernel::IngestOutcome::Applied { .. } => {
            shared.counters.applied.fetch_add(1, Ordering::Relaxed);
        }
        crate::responsibility::kernel::IngestOutcome::Duplicate => {
            shared.counters.duplicate.fetch_add(1, Ordering::Relaxed);
        }
        crate::responsibility::kernel::IngestOutcome::BeforeWatermark => {
            shared
                .counters
                .before_watermark
                .fetch_add(1, Ordering::Relaxed);
        }
        crate::responsibility::kernel::IngestOutcome::KernelClosed
        | crate::responsibility::kernel::IngestOutcome::Rejected { .. } => {
            shared.counters.rejected.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn close_and_publish(shared: &Arc<ActorShared>, kernel: &mut WamCersKernel, sequence: &mut u64) {
    let (watermark, truncated_effects) = {
        let mut stored = shared
            .close_input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match stored.as_mut() {
            Some(input) => (
                input.watermark,
                std::mem::take(&mut input.truncated_effects),
            ),
            None => (kernel.watermark(), HashSet::new()),
        }
    };
    let close = Arc::new(kernel.close_with_truncated_effects(watermark, &truncated_effects));
    if let Ok(mut guard) = shared.last_close.write() {
        *guard = Some(Arc::clone(&close));
    }
    publish(shared, kernel, sequence, true, Some(close));
    shared.mark_done();
}

fn publish(
    shared: &Arc<ActorShared>,
    kernel: &WamCersKernel,
    sequence: &mut u64,
    closed: bool,
    close: Option<Arc<KernelClose>>,
) {
    *sequence = sequence.saturating_add(1);
    shared.counters.published.fetch_add(1, Ordering::Relaxed);
    let snapshot = Arc::new(kernel.snapshot());
    let published = Arc::new(PublishedSnapshot {
        schema: ACTOR_SCHEMA.to_string(),
        sequence: *sequence,
        watermark: snapshot.watermark,
        kernel: Arc::clone(&snapshot),
        closed,
        close,
        metrics: shared.metrics(),
        published_at: Instant::now(),
    });
    if let Ok(mut guard) = shared.published.write() {
        *guard = Some(published);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::responsibility::wam::FactKind;

    fn fact(id: &str, kind: FactKind, order: u64) -> WamFact {
        WamFact {
            fact_id: id.to_string(),
            claim_key: "claim".to_string(),
            kind,
            order,
            observed_at_ns: order,
            ..WamFact::default()
        }
    }

    fn wait_until(mut predicate: impl FnMut() -> bool) -> bool {
        // The full suite runs alongside the frontend gate; 5s is enough on an
        // idle machine but can expire while 32 workers compete for the CPU.
        // This is a failure deadline, not a sleep: the normal path returns as
        // soon as the actor publishes.
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if predicate() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }

    #[test]
    fn actor_applies_facts_and_publishes_monotone_snapshots() {
        let actor = AttributionActor::spawn(ActorConfig::new("run").with_capacity(8));
        assert!(
            actor
                .ingest(fact("a", FactKind::ContentIngress, 1))
                .is_queued()
        );
        assert!(actor.ingest(fact("b", FactKind::Proposal, 2)).is_queued());
        assert!(wait_until(|| actor.metrics().applied == 2));
        actor.flush();
        assert!(wait_until(|| actor.metrics().published >= 1));
        let published = actor.snapshot().expect("published snapshot");
        assert!(published.sequence >= 1);
        assert_eq!(published.metrics.applied, 2);
        actor.close();
        assert!(actor.wait_closed(Duration::from_secs(5)).is_some());
    }

    #[test]
    fn stalled_worker_never_blocks_producer_or_reader() {
        let actor = AttributionActor::spawn(ActorConfig::new("run").with_capacity(2));
        actor.ingest(fact("warm", FactKind::Dispatch, 1));
        assert!(wait_until(|| actor.metrics().applied == 1));
        assert!(wait_until(|| actor.snapshot().is_some()));
        let baseline = actor.snapshot().expect("baseline publication");
        actor.stall_worker_for_test(Duration::from_secs(2));
        assert!(wait_until(|| actor.worker_is_stalled_for_test()));
        let started = Instant::now();
        for index in 0..200 {
            let _ = actor.ingest(fact(
                &format!("f{index}"),
                FactKind::Dispatch,
                10 + index as u64,
            ));
        }
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "producer must never block on a stalled worker"
        );
        let metrics = actor.metrics();
        assert!(metrics.dropped_low_priority + metrics.dropped_overload + metrics.coalesced > 0);
        assert!(metrics.queue_depth <= 2);
        let read_started = Instant::now();
        for _ in 0..10_000 {
            assert!(actor.snapshot().is_some());
        }
        assert!(
            read_started.elapsed() < Duration::from_secs(1),
            "reader must not wait for the worker"
        );
        assert_eq!(
            actor.snapshot().unwrap().sequence,
            baseline.sequence,
            "last-good snapshot must remain readable while the worker is stalled"
        );
    }

    #[test]
    fn duplicate_coalesces_and_high_priority_evicts_low() {
        let actor = AttributionActor::spawn(ActorConfig::new("run").with_capacity(2));
        actor.stall_worker_for_test(Duration::from_millis(500));
        assert!(wait_until(|| actor.worker_is_stalled_for_test()));
        let low_a = fact("a", FactKind::ContentIngress, 1);
        let low_b = fact("b", FactKind::ContentIngress, 2);
        assert!(actor.ingest(low_a.clone()).is_queued());
        assert!(actor.ingest(low_b).is_queued());
        assert_eq!(actor.ingest(low_a), PushOutcome::CoalescedDuplicate);
        let metrics = actor.metrics();
        assert_eq!(metrics.coalesced, 1);
        assert_eq!(
            actor.ingest(fact("high", FactKind::OsEffect, 3)),
            PushOutcome::EvictedLowPriority
        );
        assert_eq!(actor.metrics().dropped_low_priority, 1);
        assert_eq!(
            actor.ingest(fact("low-c", FactKind::ContentIngress, 4)),
            PushOutcome::DroppedLowPriority
        );
        assert_eq!(actor.metrics().dropped_low_priority, 2);
        assert_eq!(
            actor.ingest(fact("cb", FactKind::CrossAgentPropagation, 5)),
            PushOutcome::EvictedLowPriority
        );
        assert_eq!(actor.metrics().dropped_low_priority, 3);
        assert_eq!(
            actor.ingest(fact("medium", FactKind::Proposal, 6)),
            PushOutcome::DroppedOverload
        );
        assert_eq!(actor.metrics().dropped_overload, 1);
    }

    #[test]
    fn close_is_idempotent_and_facts_after_close_are_rejected() {
        let actor = AttributionActor::spawn(ActorConfig::new("run").with_capacity(8));
        actor.ingest(fact("a", FactKind::Dispatch, 1));
        assert!(wait_until(|| actor.metrics().applied == 1));
        let first = actor.close();
        assert!(!first.already_requested);
        let second = actor.close_at(Watermark::default());
        assert!(second.already_requested);
        assert_eq!(first.watermark, second.watermark);
        let close = actor
            .wait_closed(Duration::from_secs(5))
            .expect("close published");
        assert_eq!(close.closed_at, first.watermark);
        assert_eq!(
            actor.ingest(fact("late", FactKind::Dispatch, 9)),
            PushOutcome::Closed
        );
        assert_eq!(actor.last_close().unwrap().closed_at, first.watermark);
    }

    #[test]
    fn worker_panic_isolated_and_last_snapshot_survives() {
        let actor = AttributionActor::spawn(ActorConfig::new("run").with_capacity(8));
        actor.ingest(fact("a", FactKind::Dispatch, 1));
        assert!(wait_until(|| actor.metrics().applied == 1));
        assert!(wait_until(|| actor.snapshot().is_some_and(
            |published| published.kernel.watermark.revision.0 >= 1
        )));
        let sequence = actor.snapshot().unwrap().sequence;
        actor.panic_worker_for_test();
        assert!(wait_until(|| actor.is_errored()));
        assert_eq!(actor.metrics().worker_panics, 1);
        assert_eq!(actor.snapshot().unwrap().sequence, sequence);
        assert!(actor.error().is_some());
        assert_eq!(
            actor.ingest(fact("b", FactKind::Dispatch, 2)),
            PushOutcome::Closed
        );
    }

    #[test]
    fn published_snapshots_are_monotone() {
        let actor = AttributionActor::spawn(
            ActorConfig::new("run")
                .with_capacity(64)
                .with_publish_batch(8),
        );
        for index in 0..32u64 {
            assert!(
                actor
                    .ingest(fact(&format!("f{index}"), FactKind::Dispatch, 1 + index))
                    .is_queued()
            );
        }
        assert!(wait_until(|| actor.metrics().applied == 32));
        assert!(wait_until(|| actor.snapshot().is_some_and(
            |published| published.kernel.watermark.revision.0 >= 32
        )));
        let mut last_sequence = 0u64;
        let mut last_order = 0u64;
        let mut last_revision = 0u64;
        for _ in 0..200 {
            if let Some(published) = actor.snapshot() {
                assert!(published.sequence >= last_sequence);
                assert!(published.watermark.capture_order >= last_order);
                assert!(published.watermark.revision.0 >= last_revision);
                last_sequence = published.sequence;
                last_order = published.watermark.capture_order;
                last_revision = published.watermark.revision.0;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(last_revision >= 32);
    }
}
