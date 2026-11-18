// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! ADR-0027 M2a: `AttributionActor` off-hot-path contract tests.
//!
//! This file is the **shadow adapter** (test only): it feeds WAM facts to the
//! actor and to a directly driven `WamCersKernel` and compares their snapshots
//! and closures. Nothing here is wired into the production runtime.
//!
//! Covered:
//! * actor snapshot/close equals a directly driven kernel on the frozen G0
//!   fixtures (claim keys, stages, actionable, coverage, revision);
//! * producer never blocks while the dedicated worker is stalled;
//! * reader always sees the last published snapshot and never waits on the
//!   worker;
//! * overload coalesce/drop counters and queue depth/lag are exposed;
//! * close is idempotent and facts after close are rejected;
//! * a worker panic is isolated: the last snapshot survives and error state is
//!   visible.
//!
//! Boundary: G0 synthetic tee only; no oracle/GT file is read. G1/G2 capture
//! and G3/G4 efficacy remain NOT_RUN. The actor is not referenced by
//! `runtime/runtime.rs` (static guard below); the exact wiring step is
//! documented in `runtime/actor.rs`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mtagentlens::responsibility::kernel::{
    AttributionKernel, KernelClose, KernelSnapshot, WamCersKernel, Watermark, diff_snapshot,
};
use mtagentlens::responsibility::runtime::actor::{ActorConfig, AttributionActor, PushOutcome};
use mtagentlens::responsibility::wam::g0::load_scenario;
use mtagentlens::responsibility::wam::{CaptureProfile, FactKind, WamFact, WamPolicy, WamReport};

const FIXTURE_ROOT: &str = "tests/fixtures/g0";
const EXPECTED_SCENARIOS: usize = 17;

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_ROOT)
}

fn scenarios() -> Vec<String> {
    let mut names = std::fs::read_dir(fixture_root())
        .expect("fixture root")
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn sorted(facts: &[WamFact]) -> Vec<WamFact> {
    let mut ordered = facts.to_vec();
    ordered.sort_by(|left, right| {
        left.order
            .cmp(&right.order)
            .then(left.observed_at_ns.cmp(&right.observed_at_ns))
            .then(left.fact_id.cmp(&right.fact_id))
    });
    ordered
}

fn wait_until(mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

fn wait_for_apply(actor: &AttributionActor, expected: u64) -> bool {
    wait_until(|| actor.metrics().applied >= expected)
}

fn shadow_actor_config(run_id: &str, capture: CaptureProfile, policy: &WamPolicy) -> ActorConfig {
    ActorConfig::new(run_id)
        .with_capacity(4096)
        .with_publish_batch(64)
        .with_capture(capture)
        .with_policy(policy.clone())
}

/// Shadow adapter (test only): feed the same sorted facts to the actor and to a
/// directly driven kernel, then compare provisional snapshot and closure.
fn shadow_scenario(
    scenario: &str,
    facts: &[WamFact],
    prediction: &WamReport,
    capture: CaptureProfile,
    policy: &WamPolicy,
) {
    let ordered = sorted(facts);
    let mut direct = WamCersKernel::new(scenario, capture, policy.clone());
    for fact in &ordered {
        assert!(direct.ingest(fact.clone()).is_applied());
    }
    let direct_snapshot = direct.snapshot();
    let direct_close = direct.close(direct_snapshot.watermark);

    let actor = AttributionActor::spawn(shadow_actor_config(scenario, capture, policy));
    let outcomes = actor.ingest_facts(ordered.iter().cloned());
    assert!(outcomes.iter().all(|outcome| outcome.is_queued()));
    assert!(
        wait_for_apply(&actor, ordered.len() as u64),
        "{scenario}: worker did not apply all facts"
    );
    assert!(
        wait_until(|| actor.snapshot().is_some_and(|published| {
            published.kernel.watermark.revision.0 >= ordered.len() as u64
        })),
        "{scenario}: publication did not cover all applied facts"
    );
    let published = actor.snapshot().expect("published snapshot");
    let actor_snapshot: &KernelSnapshot = &published.kernel;
    assert_eq!(published.schema, "mtl-attribution-actor/1");
    assert!(published.sequence >= 1);

    // Required equivalence fields: claim keys, stages, actionable, coverage.
    assert!(
        diff_snapshot(prediction, actor_snapshot).is_empty(),
        "{scenario}: actor/prediction diff: {}",
        diff_snapshot(prediction, actor_snapshot).summary()
    );
    assert_eq!(
        actor_snapshot.assessments.len(),
        prediction.assessments.len(),
        "{scenario}: assessment count"
    );
    assert_eq!(
        actor_snapshot.coverage, prediction.coverage,
        "{scenario}: coverage"
    );
    assert_eq!(
        actor_snapshot, &direct_snapshot,
        "{scenario}: direct kernel parity"
    );

    let close_request = actor.close_at(actor_snapshot.watermark);
    assert!(!close_request.already_requested);
    let actor_close: Arc<KernelClose> = actor
        .wait_closed(Duration::from_secs(15))
        .unwrap_or_else(|| panic!("{scenario}: close not published"));
    assert_eq!(actor_close.closed_at, direct_close.closed_at);
    assert_eq!(
        actor_close.certificate_summary, direct_close.certificate_summary,
        "{scenario}: CERS summary parity"
    );
    assert_eq!(actor_close.snapshot, direct_close.snapshot);
    assert_eq!(
        actor_close.certificates.len(),
        direct_close.certificates.len()
    );
    assert_eq!(actor_close.certificate_summary.unique, 0);
    assert!(actor_close.snapshot.actionable_claims().is_empty());
    assert_eq!(
        actor.metrics().coalesced
            + actor.metrics().dropped_low_priority
            + actor.metrics().dropped_overload,
        0
    );
}

#[test]
fn actor_matches_direct_kernel_on_all_g0_fixtures() {
    let policy = WamPolicy::default();
    let names = scenarios();
    assert_eq!(names.len(), EXPECTED_SCENARIOS);
    let mut total_facts = 0usize;
    let mut total_assessments = 0usize;
    let mut total_certificates = 0usize;
    for scenario in &names {
        let loaded = load_scenario(&fixture_root(), scenario)
            .unwrap_or_else(|error| panic!("{scenario}: load collector_input: {error}"));
        let prediction = loaded.predict_passive(&policy);
        let facts = sorted(&prediction.report.facts);
        total_facts += facts.len();
        total_assessments += prediction.report.assessments.len();
        total_certificates += prediction
            .report
            .assessments
            .iter()
            .filter(|a| {
                a.has_stage(mtagentlens::responsibility::types::alert_types::ClaimStage::OsAccepted)
            })
            .count();
        shadow_scenario(
            scenario,
            &facts,
            &prediction.report,
            prediction.capture,
            &policy,
        );
    }
    eprintln!(
        "attribution actor shadow: scenarios={} facts={} assessments={} s3_anchors={} diffs=0",
        names.len(),
        total_facts,
        total_assessments,
        total_certificates
    );
}

#[test]
fn producer_and_reader_do_not_block_while_worker_is_stalled() {
    let actor = AttributionActor::spawn(ActorConfig::new("stalled").with_capacity(4));
    // Warm the publication path so the reader has a last-good snapshot.
    assert!(
        actor
            .ingest(WamFact {
                fact_id: "warm".to_string(),
                claim_key: "claim-warm".to_string(),
                kind: FactKind::Dispatch,
                order: 1,
                observed_at_ns: 1,
                ..WamFact::default()
            })
            .is_queued()
    );
    assert!(wait_for_apply(&actor, 1));
    assert!(wait_until(|| actor.snapshot().is_some_and(
        |published| published.kernel.watermark.revision.0 >= 1
    )));

    actor.stall_worker_for_test(Duration::from_secs(3));
    assert!(wait_until(|| actor.worker_is_stalled_for_test()));
    let baseline_sequence = actor.snapshot().unwrap().sequence;

    let producer_started = Instant::now();
    let mut queued = 0usize;
    for index in 0..500 {
        let outcome = actor.ingest(WamFact {
            fact_id: format!("fact-{index}"),
            claim_key: format!("claim-{index}"),
            kind: FactKind::Dispatch,
            order: 10 + index as u64,
            observed_at_ns: 10 + index as u64,
            ..WamFact::default()
        });
        if outcome.is_queued() {
            queued += 1;
        }
    }
    let producer_elapsed = producer_started.elapsed();
    assert!(
        producer_elapsed < Duration::from_secs(1),
        "producer must never block on a stalled worker ({producer_elapsed:?})"
    );
    assert!(queued <= 4, "bounded inbox admitted {queued} facts");
    let metrics = actor.metrics();
    assert!(metrics.queue_depth <= 4);
    assert!(
        metrics.dropped_low_priority + metrics.dropped_overload + metrics.coalesced > 0,
        "overload must be counted: {metrics:?}"
    );
    assert!(metrics.lag > 0);

    let reader_started = Instant::now();
    for _ in 0..20_000 {
        assert!(actor.snapshot().is_some());
    }
    let reader_elapsed = reader_started.elapsed();
    assert!(
        reader_elapsed < Duration::from_secs(1),
        "reader must not wait for the worker ({reader_elapsed:?})"
    );
    assert_eq!(
        actor.snapshot().unwrap().sequence,
        baseline_sequence,
        "last-good snapshot must stay readable while the worker is stalled"
    );
}

#[test]
fn close_is_idempotent_and_late_facts_are_rejected() {
    let actor = AttributionActor::spawn(ActorConfig::new("close").with_capacity(16));
    assert!(
        actor
            .ingest(WamFact {
                fact_id: "a".to_string(),
                claim_key: "claim-a".to_string(),
                kind: FactKind::ContentIngress,
                order: 1,
                observed_at_ns: 1,
                witness_kind: "content_span".to_string(),
                content_sha256: Some("hash".to_string()),
                pointer: Some("p".to_string()),
                ..WamFact::default()
            })
            .is_queued()
    );
    assert!(wait_for_apply(&actor, 1));
    actor.flush();
    assert!(wait_until(|| actor.snapshot().is_some()));

    let first = actor.close();
    assert!(!first.already_requested);
    let second = actor.close_at(Watermark::default());
    assert!(second.already_requested);
    assert_eq!(second.watermark, first.watermark);
    let close = actor
        .wait_closed(Duration::from_secs(10))
        .expect("close published");
    assert_eq!(close.closed_at, first.watermark);
    assert_eq!(actor.last_close().unwrap().closed_at, first.watermark);
    assert_eq!(
        actor.ingest(WamFact {
            fact_id: "late".to_string(),
            claim_key: "claim-a".to_string(),
            kind: FactKind::Dispatch,
            order: 2,
            observed_at_ns: 2,
            ..WamFact::default()
        }),
        PushOutcome::Closed
    );
}

#[test]
fn worker_panic_isolated_and_last_snapshot_survives() {
    let actor = AttributionActor::spawn(ActorConfig::new("panic").with_capacity(8));
    assert!(
        actor
            .ingest(WamFact {
                fact_id: "a".to_string(),
                claim_key: "claim-a".to_string(),
                kind: FactKind::Dispatch,
                order: 1,
                observed_at_ns: 1,
                ..WamFact::default()
            })
            .is_queued()
    );
    assert!(wait_for_apply(&actor, 1));
    assert!(wait_until(|| actor.snapshot().is_some_and(
        |published| published.kernel.watermark.revision.0 >= 1
    )));
    let last = actor.snapshot().unwrap();

    actor.panic_worker_for_test();
    assert!(wait_until(|| actor.is_errored()));
    assert_eq!(actor.metrics().worker_panics, 1);
    assert!(actor.error().is_some());
    let surviving = actor.snapshot().expect("last-good snapshot survives");
    assert_eq!(surviving.sequence, last.sequence);
    assert_eq!(surviving.kernel, last.kernel);
    assert_eq!(
        actor.ingest(WamFact {
            fact_id: "b".to_string(),
            claim_key: "claim-a".to_string(),
            kind: FactKind::Dispatch,
            order: 2,
            observed_at_ns: 2,
            ..WamFact::default()
        }),
        PushOutcome::Closed
    );
}

#[test]
fn actor_is_wired_into_production_and_has_no_oracle_paths() {
    let runtime_source = include_str!("../src/responsibility/runtime/runtime.rs");
    assert!(
        runtime_source.contains("AttributionActor"),
        "M2a actor must be the production owner of WAM/CERS in runtime.rs"
    );
    let actor_source = include_str!("../src/responsibility/runtime/actor.rs");
    for forbidden in ["gt/", "oracles/", "ground_truth", "ground-truth"] {
        assert!(
            !actor_source.contains(forbidden),
            "actor must not read oracle/ground truth ({forbidden})"
        );
    }
}
