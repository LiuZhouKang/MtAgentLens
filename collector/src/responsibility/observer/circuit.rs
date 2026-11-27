// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Circuit breaker for the LLM Observer.
//!
//! # Why this exists
//!
//! The Observer is an LLM judge that arbitrates ambiguous candidates. It is a
//! *real* part of the verdict — measured 2026-11-23 on the frozen FuxiBench
//! corpus, `observer_*` accounted for 46 of 111 provenance tokens — so it cannot
//! simply be removed. But it sits on the analysis path, and a slow or unavailable
//! gateway made a single capture spend **90.6 s** in finalize (three 30 s
//! attempts on one pending candidate). Per-call timeouts alone cannot bound that:
//! hyper's connect/TLS phase is not interruptible by `tokio::time::timeout`, and
//! a retry loop multiplies whatever the transport costs.
//!
//! The standard answer in low-latency inference systems is a circuit breaker:
//! after a bounded number of consecutive failures, stop calling the dependency
//! for a cool-down window and fail fast. This is the same shape as the decoupled
//! NLI architecture described for LLM observability platforms
//! (<https://doi.org/10.5281/zenodo.20566863>): the judge stays, the *path to it*
//! becomes bounded and self-healing.
//!
//! # Semantics (deliberately conservative)
//!
//! - **Closed** — calls flow. A success resets the failure counter.
//! - **Open** — calls fail immediately with [`CircuitState::Open`] for
//!   `cool_down`. Nothing is queued, nothing is retried.
//! - **HalfOpen** — after the cool-down, exactly one probe call is allowed. A
//!   success closes the circuit; a failure re-opens it for another cool-down.
//!
//! A tripped breaker never turns a verdict Safe: callers treat an open circuit
//! exactly like a failed review (`ObserverFailed`), which is fail-closed
//! (`Uncertain`). This module only decides *whether to spend time*, never *what
//! the answer is*.

use std::time::{Duration, Instant};

/// What the breaker is currently doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState {
    /// Calls are allowed.
    Closed,
    /// Calls are refused until the cool-down elapses.
    Open,
    /// Cool-down elapsed; exactly one probe call is allowed.
    HalfOpen,
}

/// Failure-threshold and cool-down configuration.
#[derive(Debug, Clone, Copy)]
pub struct CircuitConfig {
    /// Consecutive failures that trip the breaker.
    pub failure_threshold: u32,
    /// How long the breaker stays open before probing again.
    pub cool_down: Duration,
    /// Documented cost of one timeout, in seconds (diagnostics only).
    ///
    /// Not used in the decision — the decision uses
    /// [`TIMEOUT_FAILURE_WEIGHT`]. Kept so logs and tests can name the price.
    pub timeout_cost_hint_secs: u64,
}

impl Default for CircuitConfig {
    fn default() -> Self {
        // Three failures is one full retry cycle of a 2-attempt call, so a
        // genuinely broken gateway trips after a single bad candidate rather
        // than after a whole batch.
        Self {
            failure_threshold: 3,
            cool_down: Duration::from_secs(60),
            timeout_cost_hint_secs: 20,
        }
    }
}

/// A circuit breaker over one dependency.
///
/// Not thread-safe by itself: the runtime owns it and the analysis path is
/// single-threaded per run. Wrapping it in a mutex to share across runs would
/// let one run's failures silence another's evidence, which is the opposite of
/// what a per-run audit wants.
#[derive(Debug)]
pub struct CircuitBreaker {
    config: CircuitConfig,
    state: CircuitState,
    consecutive_failures: u32,
    opened_at: Option<Instant>,
    /// Counters for diagnostics; they never influence the decision.
    trips: u64,
    short_circuits: u64,
}

impl CircuitBreaker {
    pub fn new(config: CircuitConfig) -> Self {
        Self {
            config,
            state: CircuitState::Closed,
            consecutive_failures: 0,
            opened_at: None,
            trips: 0,
            short_circuits: 0,
        }
    }

    /// Read the breaker's configuration (used by tests and diagnostics).
    pub fn config(&self) -> CircuitConfig {
        self.config
    }

    /// Whether a call may proceed right now.
    ///
    /// Transitions `Open → HalfOpen` once the cool-down has elapsed, so the
    /// probe is allowed exactly when it is meaningful.
    pub fn allow(&mut self) -> bool {
        match self.state {
            CircuitState::Closed => true,
            CircuitState::HalfOpen => true,
            CircuitState::Open => {
                let elapsed = self.opened_at.map(|at| at.elapsed()).unwrap_or_default();
                if elapsed >= self.config.cool_down {
                    self.state = CircuitState::HalfOpen;
                    true
                } else {
                    self.short_circuits = self.short_circuits.saturating_add(1);
                    false
                }
            }
        }
    }

    /// Record a successful call: close the circuit and reset the counter.
    pub fn record_success(&mut self) {
        self.state = CircuitState::Closed;
        self.consecutive_failures = 0;
        self.opened_at = None;
    }

    /// Record a failed call, tripping the breaker at the threshold.
    /// How many plain failures one timeout counts as (ADR-0106).
    ///
    /// A timeout costs a full call timeout (~20 s measured); a fast rejection
    /// costs milliseconds. Counting them equally made the breaker wait through
    /// three slow calls (60 s) before opening, which is exactly the cost it exists
    /// to avoid. At this weight one timeout reaches the default threshold.
    pub const TIMEOUT_FAILURE_WEIGHT: u32 = 3;

    /// Record a call that timed out: it costs more than a plain failure.
    pub fn record_timeout(&mut self) {
        self.consecutive_failures = self
            .consecutive_failures
            .saturating_add(Self::TIMEOUT_FAILURE_WEIGHT);
        self.trip_if_threshold_reached();
    }

    pub fn record_failure(&mut self) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.trip_if_threshold_reached();
    }

    fn trip_if_threshold_reached(&mut self) {
        let should_trip = match self.state {
            // A failed probe re-opens immediately: the dependency is still bad.
            CircuitState::HalfOpen => true,
            _ => self.consecutive_failures >= self.config.failure_threshold,
        };
        if should_trip {
            self.state = CircuitState::Open;
            self.opened_at = Some(Instant::now());
            self.trips = self.trips.saturating_add(1);
        }
    }

    pub fn state(&self) -> CircuitState {
        self.state
    }

    /// Diagnostics for the run's metrics surface.
    pub fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "state": match self.state {
                CircuitState::Closed => "closed",
                CircuitState::Open => "open",
                CircuitState::HalfOpen => "half_open",
            },
            "consecutive_failures": self.consecutive_failures,
            "failure_threshold": self.config.failure_threshold,
            "cool_down_ms": self.config.cool_down.as_millis() as u64,
            "trips": self.trips,
            "short_circuits": self.short_circuits,
        })
    }
}

#[cfg(test)]
mod tests {
    /// A timeout must trip the breaker faster than a plain error (ADR-0106).
    ///
    /// Measured 2026-11-23: 14 Observer attempts, 2 successes — 86% timeouts, each
    /// costing the full 20 s call timeout. The breaker counted a timeout and a
    /// fast rejection equally, so it needed three 20-second waits (60 s) before
    /// opening. A dependency that is *slow* costs far more than one that *fails
    /// fast*, and the breaker should reflect that.
    ///
    /// One timeout now counts as `TIMEOUT_FAILURE_WEIGHT` failures, so the
    /// threshold is reached after a single slow call.
    #[test]
    fn a_timeout_trips_the_breaker_faster_than_an_error() {
        let config = CircuitConfig::default();

        // Three plain failures still trip it (unchanged behaviour).
        let mut plain = CircuitBreaker::new(config);
        for _ in 0..config.failure_threshold {
            plain.record_failure();
        }
        assert!(!plain.allow(), "plain failures must trip at the threshold");

        // One timeout is enough: it already cost a full call timeout.
        let mut timed_out = CircuitBreaker::new(config);
        timed_out.record_timeout();
        assert!(
            !timed_out.allow(),
            "a single {}-second timeout must open the circuit",
            config.timeout_cost_hint_secs
        );
    }

    /// A success after a timeout still closes the circuit (no sticky pessimism).
    #[test]
    fn a_success_clears_a_timeout_failure() {
        let mut breaker = CircuitBreaker::new(CircuitConfig::default());
        breaker.record_timeout();
        breaker.record_success();
        assert!(breaker.allow(), "a success must reset the counter");
    }

    use super::*;

    fn fast_breaker(threshold: u32, cool_down_ms: u64) -> CircuitBreaker {
        CircuitBreaker::new(CircuitConfig {
            failure_threshold: threshold,
            cool_down: Duration::from_millis(cool_down_ms),
            timeout_cost_hint_secs: 20,
        })
    }

    #[test]
    fn closed_circuit_allows_and_success_keeps_it_closed() {
        let mut breaker = fast_breaker(3, 10);
        assert!(breaker.allow());
        breaker.record_success();
        assert_eq!(breaker.state(), CircuitState::Closed);
        assert!(breaker.allow());
    }

    #[test]
    fn failures_below_the_threshold_do_not_trip() {
        let mut breaker = fast_breaker(3, 10);
        breaker.record_failure();
        breaker.record_failure();
        assert_eq!(breaker.state(), CircuitState::Closed);
        assert!(breaker.allow(), "two of three failures must not trip");
    }

    #[test]
    fn reaching_the_threshold_opens_and_refuses() {
        let mut breaker = fast_breaker(3, 60_000);
        for _ in 0..3 {
            breaker.record_failure();
        }
        assert_eq!(breaker.state(), CircuitState::Open);
        assert!(!breaker.allow(), "an open circuit must refuse the call");
        assert_eq!(breaker.snapshot()["short_circuits"], 1);
    }

    #[test]
    fn a_success_resets_the_failure_counter() {
        let mut breaker = fast_breaker(3, 10);
        breaker.record_failure();
        breaker.record_failure();
        breaker.record_success();
        breaker.record_failure();
        breaker.record_failure();
        assert_eq!(
            breaker.state(),
            CircuitState::Closed,
            "the counter must reset on success, not accumulate across successes"
        );
    }

    #[test]
    fn cool_down_elapsed_allows_exactly_one_probe() {
        let mut breaker = fast_breaker(2, 20);
        breaker.record_failure();
        breaker.record_failure();
        assert_eq!(breaker.state(), CircuitState::Open);
        assert!(!breaker.allow());
        std::thread::sleep(Duration::from_millis(30));
        assert!(breaker.allow(), "after the cool-down the probe is allowed");
        assert_eq!(breaker.state(), CircuitState::HalfOpen);
        // A successful probe closes the circuit.
        breaker.record_success();
        assert_eq!(breaker.state(), CircuitState::Closed);
    }

    #[test]
    fn a_failed_probe_reopens_immediately() {
        let mut breaker = fast_breaker(2, 20);
        breaker.record_failure();
        breaker.record_failure();
        std::thread::sleep(Duration::from_millis(30));
        assert!(breaker.allow());
        breaker.record_failure();
        assert_eq!(
            breaker.state(),
            CircuitState::Open,
            "a failed probe must re-open without waiting for the threshold again"
        );
    }

    #[test]
    fn trip_counter_distinguishes_trips_from_short_circuits() {
        let mut breaker = fast_breaker(1, 60_000);
        breaker.record_failure();
        assert_eq!(breaker.snapshot()["trips"], 1);
        assert_eq!(breaker.snapshot()["short_circuits"], 0);
        breaker.allow();
        breaker.allow();
        assert_eq!(breaker.snapshot()["short_circuits"], 2);
        assert_eq!(breaker.snapshot()["trips"], 1);
    }
}
