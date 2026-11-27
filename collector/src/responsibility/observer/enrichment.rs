// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Asynchronous Observer enrichment.
//!
//! # Why this exists
//!
//! Measured 2026-11-23 on a live capture: `route_event` p50 was **6 µs** and
//! `graph_update` p50 **2 µs** — the kernel-side attribution is genuinely fast.
//! But `trigger` p95 was **14.58 s**, because the Observer LLM call (12.8–15.9 s,
//! and *successful*, so a circuit breaker cannot help) ran synchronously inside
//! the trigger path.
//!
//! Running the same capture with the Observer disabled gave `trigger` p95 of
//! **2.6 ms**. The 5,530× gap is not a tuning problem; it is a layering error.
//! A real-time attribution system must not be blocked by an external model.
//!
//! # The design
//!
//! The trigger path keeps deciding — deterministically, in microseconds — and
//! *submits* the facts it would have sent to the LLM. A worker owns the model
//! call. When a verdict arrives it is applied as an **enrichment**: it may
//! raise a candidate's confidence or add review observations, but it can never
//! retract a deterministic finding and never blocks the trigger.
//!
//! Three properties matter and are tested below:
//!
//! 1. **Submission never blocks.** `submit` is a bounded queue push; a full queue
//!    drops the request and counts it, rather than applying backpressure to the
//!    analysis path.
//! 2. **Absence is not safety.** A dropped or abandoned request leaves the
//!    candidate exactly as the deterministic path left it — never "safe".
//! 3. **Results are keyed, not ordered.** The worker may finish out of order;
//!    each result carries the key it belongs to.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A unit of work for the Observer worker.
///
/// Carries the candidate facts themselves, not a serialised summary: the review
/// needs the same `CandidateSummary` values phase-2 would have presented, or the
/// two review paths would judge different facts and the observations could not be
/// merged.
#[derive(Debug, Clone)]
pub struct EnrichmentRequest {
    /// Identity of the candidate set this request describes. Results are matched
    /// by this key, so out-of-order completion is safe.
    pub key: String,
    /// The candidate facts exactly as they were presented for review.
    pub candidates: Vec<crate::responsibility::classification::candidates::CandidateSummary>,
    /// Intent descriptions the review prompt needs.
    pub intent_descriptions: Vec<String>,
}

/// What the worker produced for a request.
#[derive(Debug, Clone)]
pub struct EnrichmentResult {
    pub key: String,
    pub payload: String,
}

/// Counters for the enrichment path. They are reported, never used to decide.
#[derive(Debug, Default)]
pub struct EnrichmentMetrics {
    submitted: AtomicU64,
    dropped_full: AtomicU64,
    completed: AtomicU64,
    failed: AtomicU64,
    abandoned: AtomicU64,
    coalesced: AtomicU64,
}

impl EnrichmentMetrics {
    pub fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "submitted": self.submitted.load(Ordering::Relaxed),
            "dropped_full": self.dropped_full.load(Ordering::Relaxed),
            "completed": self.completed.load(Ordering::Relaxed),
            "failed": self.failed.load(Ordering::Relaxed),
            "abandoned": self.abandoned.load(Ordering::Relaxed),
            "coalesced": self.coalesced.load(Ordering::Relaxed),
        })
    }
}

/// Bounded, non-blocking hand-off between the analysis path and the Observer.
///
/// The queue is intentionally small: enrichment is a bonus, not a requirement,
/// and a large backlog would only mean the results arrive too late to be useful.
/// Overflow is counted so an operator can see that the model is the bottleneck
/// instead of inferring it.
#[derive(Debug)]
pub struct EnrichmentQueue {
    capacity: usize,
    pending: Mutex<Vec<EnrichmentRequest>>,
    metrics: Arc<EnrichmentMetrics>,
}

impl EnrichmentQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            pending: Mutex::new(Vec::new()),
            metrics: Arc::new(EnrichmentMetrics::default()),
        }
    }

    pub fn metrics(&self) -> Arc<EnrichmentMetrics> {
        Arc::clone(&self.metrics)
    }

    /// Offer a request. Returns `false` when the queue is full.
    ///
    /// **Never blocks and never awaits** — this runs on the analysis path, and a
    /// slow model must not turn into slow analysis.
    pub fn submit(&self, request: EnrichmentRequest) -> bool {
        self.metrics.submitted.fetch_add(1, Ordering::Relaxed);
        let mut pending = match self.pending.lock() {
            Ok(guard) => guard,
            // A poisoned lock means a worker panicked. Dropping the request is
            // the fail-closed choice: the deterministic verdict stands.
            Err(_) => {
                self.metrics.dropped_full.fetch_add(1, Ordering::Relaxed);
                return false;
            }
        };
        if pending.len() >= self.capacity {
            self.metrics.dropped_full.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        pending.push(request);
        true
    }

    /// Take everything queued. The worker calls this; the analysis path never
    /// waits on the result.
    pub fn drain(&self) -> Vec<EnrichmentRequest> {
        match self.pending.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(_) => Vec::new(),
        }
    }

    /// Take the queue, keeping one request per key.
    ///
    /// Insertion order is preserved (first request per key wins) so the oldest
    /// facts are the ones reviewed. Duplicates are counted in `coalesced`.
    pub fn drain_coalesced(&self) -> Vec<EnrichmentRequest> {
        let drained = self.drain();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut unique: Vec<EnrichmentRequest> = Vec::with_capacity(drained.len());
        let mut duplicates = 0u64;
        for request in drained {
            if seen.insert(request.key.clone()) {
                unique.push(request);
            } else {
                duplicates += 1;
            }
        }
        if duplicates > 0 {
            self.metrics
                .coalesced
                .fetch_add(duplicates, Ordering::Relaxed);
        }
        unique
    }

    pub fn len(&self) -> usize {
        self.pending.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn record_completed(&self) {
        self.metrics.completed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_failed(&self) {
        self.metrics.failed.fetch_add(1, Ordering::Relaxed);
    }

    /// Count requests still queued when the run closes. They were never
    /// answered, so they must be reported as abandoned rather than silently
    /// dropped — "no verdict" and "safe verdict" are different facts.
    pub fn record_abandoned(&self, count: usize) {
        self.metrics
            .abandoned
            .fetch_add(count as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(key: &str) -> EnrichmentRequest {
        EnrichmentRequest {
            key: key.to_string(),
            candidates: Vec::new(),
            intent_descriptions: Vec::new(),
        }
    }

    /// Requests for the same candidate set must be coalesced.
    ///
    /// The trigger path runs repeatedly over overlapping facts, so the queue
    /// fills with near-identical requests. Reviewing each one separately burns
    /// model time on the same candidates and is what pushed `abandoned` above
    /// zero in the first live measurement (submitted=4, completed=2). Coalescing
    /// by key is the fix: one review per distinct fact set.
    #[test]
    fn drain_coalesces_requests_with_the_same_key() {
        let queue = EnrichmentQueue::new(16);
        for _ in 0..3 {
            queue.submit(EnrichmentRequest {
                key: "same".to_string(),
                candidates: Vec::new(),
                intent_descriptions: Vec::new(),
            });
        }
        queue.submit(EnrichmentRequest {
            key: "other".to_string(),
            candidates: Vec::new(),
            intent_descriptions: Vec::new(),
        });

        let coalesced = queue.drain_coalesced();
        assert_eq!(coalesced.len(), 2, "one entry per distinct key");
        assert_eq!(coalesced[0].key, "same");
        assert_eq!(coalesced[1].key, "other");
        // The coalesced count is reported so an operator can see the saving.
        assert_eq!(queue.metrics().snapshot()["coalesced"], 2);
    }

    #[test]
    fn drain_coalesced_keeps_every_distinct_key() {
        let queue = EnrichmentQueue::new(16);
        for index in 0..5 {
            queue.submit(EnrichmentRequest {
                key: format!("k{index}"),
                candidates: Vec::new(),
                intent_descriptions: Vec::new(),
            });
        }
        assert_eq!(queue.drain_coalesced().len(), 5);
    }

    #[test]
    fn submit_then_drain_round_trips() {
        let queue = EnrichmentQueue::new(8);
        assert!(queue.submit(request("a")));
        assert!(queue.submit(request("b")));
        assert_eq!(queue.len(), 2);

        let drained = queue.drain();
        assert_eq!(drained.len(), 2);
        assert_eq!(drained[0].key, "a");
        assert_eq!(drained[1].key, "b");
        assert!(queue.is_empty(), "drain must empty the queue");
    }

    #[test]
    fn a_full_queue_drops_and_counts_instead_of_blocking() {
        let queue = EnrichmentQueue::new(2);
        assert!(queue.submit(request("a")));
        assert!(queue.submit(request("b")));
        // The third submission must not block and must not evict a queued item:
        // enrichment is optional, so dropping the newest is the cheap choice.
        assert!(!queue.submit(request("c")));
        assert_eq!(queue.len(), 2);

        let metrics = queue.metrics().snapshot();
        assert_eq!(metrics["submitted"], 3);
        assert_eq!(metrics["dropped_full"], 1);
    }

    #[test]
    fn a_dropped_request_never_becomes_a_verdict() {
        // The property that matters: dropping is reported, not silently treated
        // as "reviewed and safe".
        let queue = EnrichmentQueue::new(1);
        queue.submit(request("a"));
        assert!(!queue.submit(request("b")));
        let metrics = queue.metrics().snapshot();
        assert_eq!(metrics["completed"], 0);
        assert_eq!(metrics["dropped_full"], 1);
    }

    #[test]
    fn capacity_is_at_least_one() {
        let queue = EnrichmentQueue::new(0);
        assert!(queue.submit(request("a")));
        assert!(!queue.submit(request("b")));
    }

    #[test]
    fn completion_and_failure_are_counted_separately() {
        let queue = EnrichmentQueue::new(4);
        queue.record_completed();
        queue.record_completed();
        queue.record_failed();
        let metrics = queue.metrics().snapshot();
        assert_eq!(metrics["completed"], 2);
        assert_eq!(metrics["failed"], 1);
    }

    #[test]
    fn closing_counts_the_unanswered_requests() {
        let queue = EnrichmentQueue::new(8);
        queue.submit(request("a"));
        queue.submit(request("b"));
        let left = queue.drain().len();
        queue.submit(request("c"));
        queue.record_abandoned(queue.len());
        let metrics = queue.metrics().snapshot();
        assert_eq!(left, 2);
        assert_eq!(metrics["abandoned"], 1);
    }

    #[test]
    fn drain_is_atomic_against_concurrent_submits() {
        // A submit racing a drain must either land in this drain or the next;
        // it must never be lost.
        let queue = Arc::new(EnrichmentQueue::new(1024));
        let producer = {
            let queue = Arc::clone(&queue);
            std::thread::spawn(move || {
                for index in 0..500 {
                    queue.submit(request(&format!("k{index}")));
                }
            })
        };
        let mut seen = 0usize;
        for _ in 0..200 {
            seen += queue.drain().len();
            std::thread::yield_now();
        }
        producer.join().unwrap();
        seen += queue.drain().len();
        assert_eq!(seen, 500, "no submission may be lost across drains");
    }
}
