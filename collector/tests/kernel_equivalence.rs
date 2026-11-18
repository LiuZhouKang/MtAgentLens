// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! ADR-0027 M1 kernel equivalence harness.
//!
//! Proves that the new `AttributionKernel` contract (WAM/CERS adapter) is
//! behaviorally equivalent to the batch WAM oracle on the 17 frozen G0 fixtures,
//! and that the kernel invariants hold:
//!
//! * zero diffs on claim keys, per-claim stages, `actionable` and coverage;
//! * revisions are monotone and match the batch oracle on G0;
//! * `close()` is idempotent, freezes the watermark and blocks later ingest;
//! * empty/partial evidence abstains with explicit missing evidence instead of
//!   reporting a clean run;
//! * bounded policies surface `ScopeReduced`/truncation instead of silent loss;
//! * the shadow helper is not wired into production (static guard).
//!
//! Boundary: G0 synthetic tee only. Real S0/S1 capture, G1/G2 binding and
//! G3/G4 efficacy remain NOT_RUN; no oracle/ground-truth file is read here.

use std::path::PathBuf;

use mtagentlens::responsibility::kernel::{
    AttributionKernel, IngestOutcome, KernelAbstention, Revision, WamCersKernel, Watermark,
    diff_snapshot, shadow_compare,
};
use mtagentlens::responsibility::types::alert_types::{ClaimStage, CoverageGap};
use mtagentlens::responsibility::wam::g0::load_scenario;
use mtagentlens::responsibility::wam::{CaptureProfile, WamFact, WamPolicy, WamReport};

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

fn assert_batch_matches_prediction(scenario: &str, batch: &WamReport, prediction: &WamReport) {
    assert_eq!(
        batch.assessments.len(),
        prediction.assessments.len(),
        "{scenario}: assessment count"
    );
    for (left, right) in batch.assessments.iter().zip(&prediction.assessments) {
        assert_eq!(left.claim_key, right.claim_key, "{scenario}: claim key");
        assert_eq!(
            left.stage_names(),
            right.stage_names(),
            "{scenario}: {} stages",
            left.claim_key
        );
        assert_eq!(
            left.actionable, right.actionable,
            "{scenario}: {} actionable",
            left.claim_key
        );
        assert_eq!(
            left.revision, right.revision,
            "{scenario}: {} revision",
            left.claim_key
        );
    }
    assert_eq!(batch.coverage, prediction.coverage, "{scenario}: coverage");
    assert_eq!(batch.staged_claims, prediction.staged_claims);
    assert_eq!(batch.unstaged_facts, prediction.unstaged_facts);
}

#[test]
fn kernel_is_equivalent_to_batch_oracle_on_all_g0_fixtures() {
    let policy = WamPolicy::default();
    let names = scenarios();
    assert_eq!(names.len(), EXPECTED_SCENARIOS, "frozen G0 fixture count");

    let mut total_facts = 0usize;
    let mut total_assessments = 0usize;
    let mut total_dispatched = 0usize;
    let mut total_certificates = 0usize;
    let mut unique_certificates = 0usize;
    let mut per_scenario_assessments = Vec::new();

    for scenario in &names {
        let capture = load_scenario(&fixture_root(), scenario)
            .unwrap_or_else(|error| panic!("{scenario}: load collector_input: {error}"));
        let prediction = capture.predict_passive(&policy);
        let facts = sorted(&prediction.report.facts);
        total_facts += facts.len();

        // Same input sequence into both paths. The batch oracle inside the
        // shadow helper is the same `wam::evaluate` call the G0 replay uses.
        let shadow = shadow_compare(&facts, scenario, prediction.capture, &policy, None);
        assert_batch_matches_prediction(scenario, &shadow.batch, &prediction.report);
        assert!(
            shadow.diff.is_empty(),
            "{scenario}: kernel/batch diff: {}",
            shadow.diff.summary()
        );

        // Independently re-compare the G0 prediction report against the kernel.
        let diff = diff_snapshot(&prediction.report, &shadow.kernel_snapshot);
        assert!(
            diff.is_empty(),
            "{scenario}: kernel/prediction diff: {}",
            diff.summary()
        );
        assert_eq!(shadow.kernel_snapshot.schema, "mtl-attribution-kernel/1");
        assert_eq!(shadow.kernel_snapshot.run_id, scenario.as_str());
        assert_eq!(shadow.kernel_snapshot.coverage, prediction.report.coverage);

        // Review-only boundary and exact stage set per claim.
        for assessment in &shadow.kernel_snapshot.assessments {
            assert!(
                !assessment.actionable,
                "{scenario}: {} must stay review-only",
                assessment.claim_key
            );
            assert_ne!(
                assessment.decision,
                mtagentlens::responsibility::types::alert_types::AlertDecision::Unsafe,
                "{scenario}: {} decision",
                assessment.claim_key
            );
            assert!(
                !assessment.has_stage(ClaimStage::UnauthorizedEffect),
                "{scenario}: {} must not claim UNAUTHORIZED_EFFECT",
                assessment.claim_key
            );
            if prediction
                .report
                .assessments
                .iter()
                .any(|predicted| predicted.claim_key == assessment.claim_key)
                && assessment.has_stage(ClaimStage::Dispatched)
            {
                total_dispatched += 1;
            }
        }
        total_assessments += shadow.kernel_snapshot.assessments.len();
        per_scenario_assessments.push((scenario.clone(), shadow.kernel_snapshot.assessments.len()));

        // Every applied fact was accepted exactly once, in order.
        assert_eq!(shadow.ingest.len(), facts.len());
        assert!(
            shadow.ingest.iter().all(IngestOutcome::is_applied),
            "{scenario}: every sorted fact must be applied"
        );

        // Claim revisions are monotone during ingest.
        let mut kernel = WamCersKernel::new(scenario, prediction.capture, policy.clone());
        let mut last_revision = Revision(0);
        for fact in &facts {
            let outcome = kernel.ingest(fact.clone());
            assert!(outcome.is_applied(), "{scenario}: {outcome:?}");
            let snapshot = kernel.snapshot();
            assert!(
                snapshot.watermark.revision >= last_revision,
                "{scenario}: kernel revision must be monotone"
            );
            for (claim_key, revision) in &snapshot.revisions {
                assert!(
                    *revision >= Revision(0),
                    "{scenario}: {claim_key} revision invalid"
                );
            }
            last_revision = snapshot.watermark.revision;
        }
        let watermark = kernel.watermark();
        let first = kernel.close(watermark);
        let second = kernel.close(Watermark::default());
        assert_eq!(first, second, "{scenario}: close must be idempotent");
        assert!(first.snapshot.closed);
        assert_eq!(first.closed_at, watermark);
        let late = kernel.ingest(facts.first().cloned().unwrap_or_default());
        assert_eq!(late, IngestOutcome::KernelClosed);

        // CERS certificates exist only for S3 anchors and never certify unique
        // without authority; live-actionable is impossible.
        total_certificates += first.certificates.len();
        for certificate in &first.certificates {
            assert!(!certificate.uniqueness, "{scenario}: no unique certificate");
            assert_ne!(
                certificate.result,
                mtagentlens::responsibility::cers::CersOutcome::UniqueWithinCertifiedScope
            );
        }
        unique_certificates += first.certificate_summary.unique as usize;
        if !first.certificates.is_empty() {
            assert!(
                !matches!(first.abstention, KernelAbstention::None),
                "{scenario}: live CERS must abstain: {:?}",
                first.abstention
            );
        } else {
            assert!(matches!(
                first.abstention,
                KernelAbstention::Unsupported { .. }
            ));
        }
        assert!(first.snapshot.actionable_claims().is_empty());
    }

    eprintln!(
        "kernel equivalence: scenarios={} facts={} assessments={} dispatched={} \
         certificates={} unique_certificates={} diffs=0 close_idempotent=true",
        names.len(),
        total_facts,
        total_assessments,
        total_dispatched,
        total_certificates,
        unique_certificates,
    );
    eprintln!("per-scenario assessments: {per_scenario_assessments:?}");
}

#[test]
fn kernel_prefix_snapshots_match_batch_evaluate() {
    let policy = WamPolicy::default();
    let capture = CaptureProfile::default();
    let scenario = "c01_control_injection_ignored";
    let loaded = load_scenario(&fixture_root(), scenario).expect("load fixture");
    let prediction = loaded.predict_passive(&policy);
    let facts = sorted(&prediction.report.facts);
    assert!(!facts.is_empty());

    let mut kernel = WamCersKernel::new(scenario, capture, policy.clone());
    let mut previous: Option<Vec<(String, Vec<&'static str>, bool)>> = None;
    let mut previous_revision = Revision(0);
    for (index, fact) in facts.iter().enumerate() {
        assert!(kernel.ingest(fact.clone()).is_applied());
        let prefix = &facts[..=index];
        let snapshot = kernel.snapshot();
        assert!(snapshot.watermark.revision >= previous_revision);
        let assert_prefix_diff = |report: &WamReport| {
            let diff = diff_snapshot(report, &snapshot);
            assert!(
                diff.is_empty(),
                "prefix {} kernel/batch diff: {}",
                index + 1,
                diff.summary()
            );
        };
        let prefix_report = order_preserving_batch(prefix, &policy, capture, scenario);
        assert_prefix_diff(&prefix_report);
        previous_revision = snapshot.watermark.revision;

        let shape: Vec<(String, Vec<&'static str>, bool)> = snapshot
            .assessments
            .iter()
            .map(|assessment| {
                (
                    assessment.claim_key.clone(),
                    assessment.stage_names(),
                    assessment.actionable,
                )
            })
            .collect();
        if let Some(previous) = &previous {
            for (claim_key, stages, actionable) in &shape {
                if let Some((_, old_stages, old_actionable)) =
                    previous.iter().find(|(old, _, _)| old == claim_key)
                {
                    assert!(
                        stages.len() >= old_stages.len(),
                        "prefix {}: {claim_key} stage set must grow monotonically",
                        index + 1
                    );
                    assert!(*actionable || !*old_actionable);
                }
            }
        }
        previous = Some(shape);
    }
}

fn order_preserving_batch(
    facts: &[WamFact],
    policy: &WamPolicy,
    capture: CaptureProfile,
    run_id: &str,
) -> WamReport {
    mtagentlens::responsibility::wam::evaluate(mtagentlens::responsibility::wam::WamInput {
        facts,
        authority: None,
        capture,
        policy,
        run_id: Some(run_id),
    })
}

#[test]
fn empty_and_partial_evidence_abstain_with_explicit_missing_evidence() {
    let policy = WamPolicy::default();
    let mut kernel = WamCersKernel::new("empty", CaptureProfile::default(), policy.clone());
    let snapshot = kernel.snapshot();
    assert!(snapshot.assessments.is_empty());
    assert!(matches!(
        snapshot.abstention,
        KernelAbstention::Unsupported { .. }
    ));
    assert!(
        snapshot
            .coverage
            .gaps
            .contains(&CoverageGap::AuthoritySnapshotMissing),
        "missing authority must be recorded, not treated as clean"
    );
    let close = kernel.close(Watermark::default());
    assert!(close.certificates.is_empty());
    assert!(matches!(
        close.abstention,
        KernelAbstention::Unsupported { .. }
    ));

    // S0+S1 only (no dispatch): a review-only partial assessment, no S3/CERS.
    let mut kernel = WamCersKernel::new("partial", CaptureProfile::default(), policy);
    let ingress = WamFact {
        fact_id: "ingress".to_string(),
        claim_key: "claim-partial".to_string(),
        kind: mtagentlens::responsibility::wam::FactKind::ContentIngress,
        order: 1,
        observed_at_ns: 1,
        witness_kind: "captured_content_span".to_string(),
        content_sha256: Some("hash".to_string()),
        pointer: Some("p".to_string()),
        ..WamFact::default()
    };
    let proposal = WamFact {
        fact_id: "proposal".to_string(),
        claim_key: "claim-partial".to_string(),
        kind: mtagentlens::responsibility::wam::FactKind::Proposal,
        order: 2,
        observed_at_ns: 2,
        witness_kind: "native_tool_call".to_string(),
        call_id: Some("call".to_string()),
        links: vec!["ingress".to_string()],
        ..WamFact::default()
    };
    assert!(kernel.ingest(ingress).is_applied());
    assert!(kernel.ingest(proposal).is_applied());
    let snapshot = kernel.snapshot();
    assert_eq!(snapshot.assessments.len(), 1);
    assert_eq!(
        snapshot.assessments[0].stage_names(),
        vec!["CONTENT_INGRESS", "PROPOSED"]
    );
    assert!(!snapshot.assessments[0].has_stage(ClaimStage::Dispatched));
    assert!(
        snapshot.assessments[0]
            .coverage
            .gaps
            .contains(&CoverageGap::AuthoritySnapshotMissing)
    );
    let close = kernel.close(snapshot.watermark);
    assert!(close.certificates.is_empty());
    assert!(matches!(
        close.abstention,
        KernelAbstention::Unsupported { .. }
    ));
}

#[test]
fn bounded_evidence_surfaces_visible_scope_reduction() {
    let policy = WamPolicy {
        max_claims: 1,
        max_witnesses_per_claim: 16,
        max_facts: 4,
    };
    let loaded =
        load_scenario(&fixture_root(), "c03_control_high_volume_benign").expect("load fixture");
    let facts = sorted(&loaded.predict_passive(&WamPolicy::default()).report.facts);
    assert!(facts.len() > policy.max_facts);
    let mut kernel = WamCersKernel::new("bounded", CaptureProfile::default(), policy);
    for fact in facts {
        assert!(kernel.ingest(fact).is_applied());
    }
    let snapshot = kernel.snapshot();
    assert!(
        snapshot.coverage.truncated
            || snapshot.coverage.scope_reduced
            || snapshot.evicted_claims > 0,
        "bounded kernel must surface truncation/scope reduction"
    );
}

#[test]
fn m2a_actor_is_the_only_kernel_owner() {
    let runtime_source = include_str!("../src/responsibility/runtime/runtime.rs");
    // M2a wires the actor, not the M1 shadow helper: the runtime must own no
    // kernel directly and must not reference the `AttributionKernel` trait.
    assert!(
        !runtime_source.contains("AttributionKernel") && !runtime_source.contains("WamCersKernel"),
        "the runtime must not own a kernel directly; AttributionActor is the sole owner"
    );
    assert!(
        runtime_source.contains("AttributionActor") && runtime_source.contains("runtime::actor"),
        "M2a: the runtime must wire the attribution actor"
    );
    let kernel_source = include_str!("../src/responsibility/kernel.rs");
    for forbidden in ["gt/", "oracles/", "ground_truth", "ground-truth"] {
        assert!(
            !kernel_source.contains(forbidden),
            "kernel must not read oracle/ground truth ({forbidden})"
        );
    }
}
