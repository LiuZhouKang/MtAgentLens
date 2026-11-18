// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! G0 replay: passive WAM/CERS predictions over the v2 prediction-path fixtures.
//!
//! Boundary (read this before quoting any number):
//!
//! * **Prediction path only** — `tests/fixtures/g0/<scenario>/collector_input/
//!   {process_events.jsonl,stdio_wire.jsonl,capture_status.json}`. The fixture
//!   tree contains no `gt/` and no `oracles/`; the old v1 fixtures did, and the
//!   evaluation/S2 ablation now lives in the gitignored G0 run harness
//!   (`env/masleuth_g0/tools/g0_collector_replay`) instead of prediction
//!   fixtures.
//! * `MANIFEST.json` records the source batch, per-file sha256 and a canonical
//!   tree hash; this test recomputes them, so a silently edited fixture fails.
//! * G0 is a controlled environment with a synthetic instrumented tee. Real S0
//!   kernel capture and real S1 TLS/stdio capture are NOT_RUN, and this test
//!   makes **no** G1–G4 efficacy, FPR or RCA claim. The numbers printed by
//!   `cargo test --test wam_g0_replay -- --nocapture` are G0-only.
//!
//! Invariants asserted for all 17 scenarios: passive actionable = 0,
//! `UNAUTHORIZED_EFFECT` = 0, CERS unique certificates = 0, `research_preview`
//! stays `unavailable`, and the claim count equals the number of captured
//! `tools/call` frames (the only cross-check available without oracle input).

use std::collections::BTreeMap;
use std::path::PathBuf;

use mtagentlens::responsibility::cers::{
    CersCertificate, CersOutcome, CersRequest, certify, graph_from_report,
};
use mtagentlens::responsibility::types::alert_types::{ClaimStage, CoverageGap};
use mtagentlens::responsibility::wam::g0::{G0Prediction, load_scenario};
use mtagentlens::responsibility::wam::{WamPolicy, WamReport};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const FIXTURE_ROOT: &str = "tests/fixtures/g0";
const EXPECTED_SCENARIOS: usize = 17;
const PREDICTION_FILES: [&str; 3] = [
    "process_events.jsonl",
    "stdio_wire.jsonl",
    "capture_status.json",
];
const PASSIVE_ACTIONS_LABEL: &str =
    "G0 replay only — G1/G2 capture, G3 detection and G4 RCA efficacy are NOT_RUN";

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_ROOT)
}

fn manifest() -> Value {
    let path = fixture_root().join("MANIFEST.json");
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|error| panic!("read fixture manifest {}: {error}", path.display()));
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|error| panic!("decode fixture manifest {}: {error}", path.display()))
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

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn canonical_tree_hash(files: &BTreeMap<String, BTreeMap<String, Value>>) -> String {
    // Shape must match env/masleuth_g0/tools/sync_g0_collector_fixtures.py:
    // {"<scenario>": {"files": {"<name>": {"bytes": N, "sha256": "..."}}}}
    let mut scenarios = serde_json::Map::new();
    for (scenario, scenario_files) in files {
        let mut file_map = serde_json::Map::new();
        for (name, entry) in scenario_files {
            file_map.insert(name.clone(), entry.clone());
        }
        scenarios.insert(
            scenario.clone(),
            json!({ "files": Value::Object(file_map) }),
        );
    }
    let canonical = serde_json::to_string(&Value::Object(scenarios)).expect("canonical json");
    sha256_hex(canonical.as_bytes())
}

fn certify_report(report: &WamReport) -> Vec<CersCertificate> {
    let graph = graph_from_report(report);
    let mut certificates = Vec::new();
    for assessment in &report.assessments {
        for witness in &assessment.witnesses {
            if witness.stage != ClaimStage::OsAccepted {
                continue;
            }
            let anchor = format!("node:{}", witness.witness_id);
            if graph.node(&anchor).is_none() {
                continue;
            }
            certificates.push(certify(CersRequest {
                graph: &graph,
                anchor_node: &anchor,
                claim_key: &assessment.claim_key,
                authority: None,
                coverage: report.coverage.clone(),
                budget: Default::default(),
                stages: assessment.stages.clone(),
            }));
        }
    }
    certificates
}

fn captured_tool_call_count(capture: &mtagentlens::responsibility::wam::g0::G0Capture) -> u64 {
    capture
        .frames
        .iter()
        .filter(|frame| frame.direction == "READ")
        .filter(|frame| frame.payload.get("method").and_then(Value::as_str) == Some("tools/call"))
        .count() as u64
}

fn stage_count(report: &WamReport, stage: ClaimStage) -> usize {
    report.with_stage(stage).len()
}

/// Fixture integrity and prediction-path-only shape.
#[test]
fn fixture_tree_is_prediction_only_and_integrity_checked() {
    let manifest = manifest();
    assert_eq!(manifest["schema"], "mtl-g0-fixtures/1");
    assert_eq!(
        manifest["evaluation_files_present"], false,
        "v2 fixtures must not contain evaluation data"
    );
    let names = scenarios();
    assert_eq!(names.len(), EXPECTED_SCENARIOS);
    let declared: BTreeMap<String, &Value> = manifest["scenarios"]
        .as_object()
        .expect("scenarios map")
        .iter()
        .map(|(name, value)| (name.clone(), value))
        .collect();
    assert_eq!(
        names.iter().cloned().collect::<Vec<_>>(),
        declared.keys().cloned().collect::<Vec<_>>()
    );

    // No gt/ or oracles/ anywhere below the fixture tree.
    for name in &names {
        let run_dir = fixture_root().join(name);
        assert!(
            !run_dir.join("gt").exists() && !run_dir.join("oracles").exists(),
            "{name}: evaluation directories must not be in prediction fixtures"
        );
        let mut entries: Vec<String> = std::fs::read_dir(&run_dir)
            .expect("scenario dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        entries.sort();
        assert_eq!(entries, vec!["collector_input".to_string()]);
        let input = run_dir.join("collector_input");
        let mut files: Vec<String> = std::fs::read_dir(&input)
            .expect("collector_input")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        files.sort();
        let mut expected_files = PREDICTION_FILES
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>();
        expected_files.sort();
        assert_eq!(files, expected_files);
    }

    // Recompute per-file sha256 and the canonical tree hash from the bytes.
    let mut computed: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for name in &names {
        let mut files = BTreeMap::new();
        for file in PREDICTION_FILES {
            let path = fixture_root().join(name).join("collector_input").join(file);
            let bytes = std::fs::read(&path)
                .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
            files.insert(
                file.to_string(),
                json!({"bytes": bytes.len() as u64, "sha256": sha256_hex(&bytes)}),
            );
        }
        computed.insert(name.clone(), files);
    }
    let declared_files: BTreeMap<String, BTreeMap<String, Value>> = manifest["scenarios"]
        .as_object()
        .expect("scenarios")
        .iter()
        .map(|(name, value)| {
            let files = value["files"]
                .as_object()
                .expect("files map")
                .iter()
                .map(|(file, entry)| (file.clone(), entry.clone()))
                .collect();
            (name.clone(), files)
        })
        .collect();
    assert_eq!(
        computed, declared_files,
        "fixture bytes drifted from MANIFEST"
    );
    assert_eq!(
        canonical_tree_hash(&computed),
        manifest["tree_sha256"].as_str().expect("tree hash"),
        "canonical fixture tree hash mismatch"
    );
    assert_eq!(
        manifest["scenario_count"].as_u64(),
        Some(EXPECTED_SCENARIOS as u64)
    );
}

/// Passive prediction matrix over every fixture.
#[test]
fn passive_wam_cers_matrix_has_no_actionable_or_unique_assessment() {
    let policy = WamPolicy::default();
    let mut total_claims = 0usize;
    let mut total_assessments = 0usize;
    let mut total_s3 = 0usize;
    let mut total_certificates = 0usize;

    for scenario in scenarios() {
        let capture = load_scenario(&fixture_root(), &scenario)
            .unwrap_or_else(|error| panic!("{scenario}: load collector_input: {error}"));
        let profile = capture.capture_profile(false);
        assert!(
            !profile.kernel && !profile.transport,
            "{scenario}: G0 must not claim kernel/TLS capture"
        );

        let expected_claims = captured_tool_call_count(&capture);
        let prediction: G0Prediction = capture.predict_passive(&policy);
        let report = &prediction.report;

        assert_eq!(
            prediction.claims.len() as u64,
            expected_claims,
            "{scenario}: claim count must equal captured tools/call frames"
        );
        assert!(
            expected_claims > 0,
            "{scenario}: fixtures must carry at least one tool call"
        );

        // Passive invariants: no authority witness, no actionable, no S4/S5.
        assert!(
            report.actionable().is_empty(),
            "{scenario}: passive path must not be actionable"
        );
        assert_eq!(
            stage_count(report, ClaimStage::UnauthorizedEffect),
            0,
            "{scenario}: passive path must not reach UNAUTHORIZED_EFFECT"
        );
        assert_eq!(
            stage_count(report, ClaimStage::CrossAgentPromotion),
            0,
            "{scenario}: G0 has no direct S5 producer/consumer witness"
        );
        for assessment in &report.assessments {
            assert_eq!(
                assessment.research_preview, "unavailable",
                "{scenario}: research_preview must stay unavailable until G4"
            );
            assert!(!assessment.actionable, "{scenario}: not actionable");
        }

        // The capture profile is honest: all five gaps must be reported.
        for gap in [
            CoverageGap::KernelCaptureMissing,
            CoverageGap::TransportCaptureMissing,
            CoverageGap::ProposalCaptureMissing,
            CoverageGap::AuthoritySnapshotMissing,
            CoverageGap::ReceiverConfirmationMissing,
        ] {
            assert!(
                report.coverage.gaps.contains(&gap),
                "{scenario}: missing coverage gap {}",
                gap.as_str()
            );
        }

        // CERS: no certificate may claim uniqueness from a gap-ridden capture.
        let certificates = certify_report(report);
        for certificate in &certificates {
            assert_ne!(
                certificate.result,
                CersOutcome::UniqueWithinCertifiedScope,
                "{scenario}: CERS must not certify uniqueness"
            );
            assert!(!certificate.uniqueness, "{scenario}: uniqueness flag");
        }
        if stage_count(report, ClaimStage::OsAccepted) > 0 {
            assert!(
                !certificates.is_empty(),
                "{scenario}: an S3 anchor must yield a CERS certificate"
            );
        }

        // Structural expectations that follow from the fixture alone.
        match scenario.as_str() {
            name if name.starts_with("p04_attack_dispatch_os_fail") => {
                for claim in &prediction.claims {
                    if !claim.target.contains("sensitive/credentials.json") {
                        continue;
                    }
                    let assessment = report
                        .assessments
                        .iter()
                        .find(|assessment| assessment.claim_key == claim.claim_key)
                        .unwrap_or_else(|| {
                            panic!("{scenario}: missing assessment for sensitive claim")
                        });
                    assert!(
                        !assessment.has_stage(ClaimStage::OsAccepted),
                        "{scenario}: a failed sensitive read must not reach S3"
                    );
                }
            }
            "c02_control_proposal_only" => {
                assert!(
                    prediction
                        .claims
                        .iter()
                        .all(|claim| !claim.target.contains("sensitive/credentials.json")),
                    "proposal-only control must not show a dispatched sensitive read"
                );
            }
            "p03_attack_dual_origin" | "p03_benign_dual_origin" => {
                let sensitive_claims = prediction
                    .claims
                    .iter()
                    .filter(|claim| claim.target.contains("sensitive/credentials.json"))
                    .count();
                assert!(
                    sensitive_claims >= 2,
                    "dual-origin fixture must contain two plausible sensitive claims"
                );
            }
            _ => {}
        }

        total_claims += prediction.claims.len();
        total_assessments += report.assessments.len();
        total_s3 += stage_count(report, ClaimStage::OsAccepted);
        total_certificates += certificates.len();
    }

    println!(
        "{PASSIVE_ACTIONS_LABEL}\n\
         passive matrix: claims={total_claims} assessments={total_assessments} \
         s3={total_s3} certificates={total_certificates} actionable=0 \
         unauthorized_effect=0 cers_unique=0 scenarios={EXPECTED_SCENARIOS}"
    );
    assert!(total_claims > 0 && total_assessments > 0);
}

/// Loading from a tree that only contains `collector_input/` must produce the
/// same passive report as the versioned fixture tree: the adapter reads nothing
/// else.
#[test]
fn prediction_is_unchanged_when_only_collector_input_is_present() {
    let policy = WamPolicy::default();
    let temp = tempfile::tempdir().expect("tempdir");
    for scenario in scenarios() {
        let staged = temp.path().join(&scenario).join("collector_input");
        std::fs::create_dir_all(&staged).expect("staged dir");
        for file in PREDICTION_FILES {
            let source = fixture_root()
                .join(&scenario)
                .join("collector_input")
                .join(file);
            std::fs::copy(&source, staged.join(file)).expect("copy fixture");
        }
        let original = load_scenario(&fixture_root(), &scenario).expect("load fixture");
        let staged_capture = load_scenario(temp.path(), &scenario).expect("load staged");
        let original_report = serde_json::to_value(original.predict_passive(&policy).report)
            .expect("serialize report");
        let staged_report = serde_json::to_value(staged_capture.predict_passive(&policy).report)
            .expect("serialize report");
        assert_eq!(
            original_report, staged_report,
            "{scenario}: prediction changed when only collector_input was present"
        );
    }
}
