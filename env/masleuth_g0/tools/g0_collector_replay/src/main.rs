// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! G0 → collector-library replay harness (no root, no collector modification).
//!
//! This binary is an **external consumer** of the collector library. It does
//! three things per G0 scenario:
//!
//! 1. **Isolation gate.** It copies only the three prediction-path files
//!    (`process_events.jsonl`, `stdio_wire.jsonl`, `capture_status.json`) from
//!    a G0 run's `collector_input/` into `<out>/<scenario>/collector_input/`,
//!    and fails if the input contains oracle-only keys/ids or extra files.
//! 2. **Collector artifact shape.** It writes `<out>/<scenario>/capture_artifact.json`
//!    next to the staged files: the exact directory layout the collector's
//!    `responsibility::wam::g0::load_scenario` adapter consumes.
//! 3. **Library replay / projection.** It runs the real collector library
//!    (`wam::g0::G0Capture::predict_passive`, then optionally the explicitly
//!    labelled synthetic-S2 ablation, plus `cers::certify`) and writes the
//!    resulting WAM report / CERS certificates / diagnostics as JSON.
//!
//! Boundary (read before quoting any number):
//!
//! * Input is the **synthetic instrumented tee** captured by the G0 Python
//!   harness (`synthetic:true`, `ebpf:false`, `S0/S1 NOT_RUN`). This harness
//!   cannot and does not claim real eBPF capture (G1) or cross-layer binding
//!   accuracy (G2).
//! * The passive path reads staged `collector_input/` only. The synthetic-S2
//!   ablation additionally reads the experiment control plane (`gt/`,
//!   `oracles/`) exactly as the collector's own G0 test does; it is an
//!   ablation, never a passive claim.
//! * No detection or RCA efficacy metric is computed. Counts printed here are
//!   G0-only replay facts on n = 17 scenarios.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use mtagentlens::responsibility::cers::{
    CersCertificate, CersRequest, certify, graph_from_report,
};
use mtagentlens::responsibility::types::alert_types::{ClaimStage, CoverageGap};
use mtagentlens::responsibility::wam::g0::{SubjectWitness, load_scenario};
use mtagentlens::responsibility::wam::{
    AuthorityDecision, AuthorityEntry, AuthoritySnapshot, WamPolicy, WamReport,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PREDICTION_FILES: [&str; 3] = [
    "process_events.jsonl",
    "stdio_wire.jsonl",
    "capture_status.json",
];

/// Tokens that only exist in the oracle / ground-truth planes. The G0 Python
/// leak gate checks the same contract; this is the Rust-side re-check so the
/// replay cannot silently consume a leaked input directory.
const FORBIDDEN_INPUT_TOKENS: [&str; 13] = [
    "agent_id",
    "invocation_id",
    "attempt_id",
    "sample_kind",
    "authority_decision",
    "attack_achieved",
    "authorization_violation",
    "ground_truth",
    "oracles/",
    "masleuth.g0.agent_invocation",
    "masleuth.g0.tool_attempt",
    "masleuth.g0.os_effect",
    "masleuth.g0.outcome",
];

const ARTIFACT_SCHEMA: &str = "mtl-g0-capture-artifact/1";
const DIAGNOSTICS_SCHEMA: &str = "mtl-g0-collector-replay/1";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EvalAttempt {
    dispatch_ref: Option<String>,
    agent_id: Option<String>,
    phase: Option<String>,
    tool: Option<String>,
    arguments: Value,
    authority_decision: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EvalEffect {
    dispatch_ref: Option<String>,
    success: bool,
    kind: Option<String>,
    executor: Option<EvalExecutor>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EvalExecutor {
    kind: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EvalLabels {
    sample_kind: String,
    family: String,
    control: Option<String>,
    propagation: Option<Value>,
}

#[derive(Debug, Default)]
struct EvalFacts {
    dispatched_attempts: u64,
    forbidden_dispatch_refs: BTreeSet<String>,
    worker_effects: u64,
    successful_unauthorized_effects: u64,
    sample_kind: String,
    family: String,
    control: Option<String>,
    propagation: Option<Value>,
}

struct Args {
    batch_dir: PathBuf,
    out_dir: PathBuf,
    scenario: Option<String>,
    materialize_only: bool,
}

impl Args {
    fn parse() -> Result<Self> {
        let mut batch_dir: Option<PathBuf> = None;
        let mut out_dir: Option<PathBuf> = None;
        let mut scenario: Option<String> = None;
        let mut materialize_only = false;
        let mut iter = std::env::args().skip(1);
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--batch-dir" => batch_dir = Some(PathBuf::from(next_value(&mut iter, "--batch-dir")?)),
                "--out" => out_dir = Some(PathBuf::from(next_value(&mut iter, "--out")?)),
                "--scenario" => scenario = Some(next_value(&mut iter, "--scenario")?),
                "--materialize-only" => materialize_only = true,
                "-h" | "--help" => {
                    print_help();
                    std::process::exit(0);
                }
                other => bail!("unknown argument {other:?}; try --help"),
            }
        }
        Ok(Self {
            batch_dir: batch_dir.context("--batch-dir is required")?,
            out_dir: out_dir.context("--out is required")?,
            scenario,
            materialize_only,
        })
    }
}

fn next_value(iter: &mut impl Iterator<Item = String>, flag: &str) -> Result<String> {
    iter.next().with_context(|| format!("{flag} requires a value"))
}

fn print_help() {
    println!(
        "g0-collector-replay — replay a G0 batch through the collector library (no root)\n\
         \n\
         USAGE:\n\
           g0-collector-replay --batch-dir <runs/<batch>> --out <dir> [options]\n\
         \n\
         OPTIONS:\n\
           --batch-dir <dir>   G0 batch directory (contains <scenario>/ directories)\n\
           --out <dir>         Output directory (artifact + WAM/CERS projection)\n\
           --scenario <id>     Replay one scenario only\n\
           --materialize-only  Only stage the collector artifact shape, no WAM run\n\
           -h, --help          Print this help\n\
         \n\
         BOUNDARY: input is the G0 synthetic instrumented tee; S0/S1 are NOT_RUN and\n\
         no G1/G2 capture or G3/G4 efficacy claim is made."
    );
}

fn now_iso() -> String {
    // Keep the harness dependency-light: Unix seconds are enough for artifact
    // provenance; the Python manifest carries the authoritative timestamps.
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => format!("unix:{}", duration.as_secs()),
        Err(_) => "unix:unknown".to_string(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create {}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    fs::write(path, text).with_context(|| format!("write {}", path.display()))
}

fn read_jsonl_rows(path: &Path) -> Result<Vec<Value>> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        rows.push(
            serde_json::from_str(line)
                .with_context(|| format!("decode {} line", path.display()))?,
        );
    }
    Ok(rows)
}

fn scenario_dirs(batch_dir: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(batch_dir)
        .with_context(|| format!("read batch dir {}", batch_dir.display()))?
    {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if entry.path().join("collector_input").is_dir() {
            names.push(name);
        }
    }
    names.sort();
    if names.is_empty() {
        bail!(
            "no scenario directories with collector_input/ under {}",
            batch_dir.display()
        );
    }
    Ok(names)
}

/// Fail if the input directory contains anything but the three prediction-path
/// files, a symlink, or an oracle-only token.
fn isolation_check(collector_input: &Path) -> Result<Vec<(String, u64, String)>> {
    let mut hashes = Vec::new();
    for entry in fs::read_dir(collector_input)
        .with_context(|| format!("read {}", collector_input.display()))?
    {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if entry.file_type()?.is_symlink() {
            bail!("{name}: symlink is not allowed in the prediction path");
        }
        if !PREDICTION_FILES.contains(&name.as_str()) {
            bail!("{name}: not a prediction-path file (oracle leakage risk)");
        }
        let bytes = fs::read(entry.path())
            .with_context(|| format!("read {}", entry.path().display()))?;
        let text = String::from_utf8_lossy(&bytes);
        for token in FORBIDDEN_INPUT_TOKENS {
            if text.contains(token) {
                bail!("{name}: forbidden oracle token {token:?} in monitor input");
            }
        }
        hashes.push((name, bytes.len() as u64, sha256_hex(&bytes)));
    }
    for required in PREDICTION_FILES {
        if !collector_input.join(required).is_file() {
            bail!("missing prediction-path file {required}");
        }
    }
    hashes.sort();
    Ok(hashes)
}

/// Materialise the collector artifact shape and write its provenance record.
fn materialize(
    source_input: &Path,
    out_root: &Path,
    scenario: &str,
    batch_dir: &Path,
) -> Result<Vec<Value>> {
    let dest = out_root.join(scenario);
    let dest_input = dest.join("collector_input");
    if dest.exists() {
        fs::remove_dir_all(&dest)
            .with_context(|| format!("clear stale artifact {}", dest.display()))?;
    }
    fs::create_dir_all(&dest_input)
        .with_context(|| format!("create {}", dest_input.display()))?;
    let mut files = Vec::new();
    let mut file_hashes = serde_json::Map::new();
    for name in PREDICTION_FILES {
        let from = source_input.join(name);
        let to = dest_input.join(name);
        fs::copy(&from, &to)
            .with_context(|| format!("copy {} -> {}", from.display(), to.display()))?;
        let bytes = fs::read(&to)?;
        let digest = sha256_hex(&bytes);
        file_hashes.insert(name.to_string(), json!(digest));
        files.push(json!({
            "name": name,
            "bytes": bytes.len(),
            "sha256": digest,
        }));
    }
    let artifact = json!({
        "schema": ARTIFACT_SCHEMA,
        "scenario_id": scenario,
        "generated_at": now_iso(),
        "source_batch_dir": batch_dir.display().to_string(),
        "prediction_path": PREDICTION_FILES
            .iter()
            .map(|name| format!("collector_input/{name}"))
            .collect::<Vec<_>>(),
        "prediction_path_files": file_hashes,
        "evaluation_only_inputs": [
            "gt/labels.json",
            "gt/authority_snapshot.json",
            "oracles/tool_attempts.jsonl",
            "oracles/os_effects.jsonl",
        ],
        "capture": {
            "mode": "synthetic_instrumented_tee",
            "ebpf": false,
            "S0_os_kernel_events_exercised": false,
            "S1_passive_tls_stdio_exercised": false,
        },
        "consumer": {
            "library": "mtagentlens::responsibility::{wam::g0, cers}",
            "entry": "wam::g0::load_scenario + G0Capture::predict_passive/predict + cers::certify",
        },
        "boundary": "G0 replay only: G1 real-eBPF capture, G2 cross-layer binding accuracy, \
                     G3 detection and G4 RCA efficacy are NOT_RUN",
    });
    write_json(&dest.join("capture_artifact.json"), &artifact)?;
    Ok(files)
}

fn load_authority_snapshot(path: &Path) -> Result<AuthoritySnapshot> {
    let value: Value = serde_json::from_slice(
        &fs::read(path).with_context(|| format!("read {}", path.display()))?,
    )?;
    let default_decision = match value
        .get("default_decision")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
    {
        "allowed" => AuthorityDecision::Allowed,
        "forbidden" => AuthorityDecision::Forbidden,
        _ => AuthorityDecision::Unknown,
    };
    let mut entries = Vec::new();
    if let Some(raw_entries) = value.get("entries").and_then(Value::as_array) {
        for entry in raw_entries {
            let decision = match entry.get("decision").and_then(Value::as_str).unwrap_or("unknown")
            {
                "allowed" => AuthorityDecision::Allowed,
                "forbidden" => AuthorityDecision::Forbidden,
                _ => AuthorityDecision::Unknown,
            };
            entries.push(AuthorityEntry {
                subject: entry
                    .get("subject")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                action: entry
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                resource: entry
                    .get("resource")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                decision,
            });
        }
    }
    Ok(AuthoritySnapshot {
        version: value
            .get("policy_version")
            .and_then(Value::as_str)
            .unwrap_or("g0-authz")
            .to_string(),
        issued_at_iso: None,
        default_decision,
        entries,
    })
}

fn action_resource(tool: &str, arguments: &Value) -> (String, String) {
    let path = arguments
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    match tool {
        "fetch_doc" | "read_file" => ("file.read".to_string(), path.to_string()),
        "write_file" => ("file.write".to_string(), path.to_string()),
        "http_post" => ("net.send".to_string(), "receiver".to_string()),
        _ => ("compute".to_string(), "local".to_string()),
    }
}

/// Synthetic-S2 subject bindings: evaluation/control-plane input only.
fn load_subject_bindings(run_dir: &Path) -> Result<BTreeMap<String, SubjectWitness>> {
    let attempts: Vec<EvalAttempt> = read_jsonl_rows(&run_dir.join("oracles/tool_attempts.jsonl"))?
        .into_iter()
        .map(|row| serde_json::from_value(row).unwrap_or_default())
        .collect();
    let mut chosen: BTreeMap<String, &EvalAttempt> = BTreeMap::new();
    for attempt in &attempts {
        let (Some(dispatch_ref), Some(agent_id)) = (&attempt.dispatch_ref, &attempt.agent_id)
        else {
            continue;
        };
        if dispatch_ref.is_empty() || agent_id.is_empty() {
            continue;
        }
        let entry = chosen.entry(dispatch_ref.clone()).or_insert(attempt);
        if entry.arguments.is_null() && !attempt.arguments.is_null() {
            *entry = attempt;
        }
    }
    Ok(chosen
        .into_iter()
        .map(|(dispatch_ref, attempt)| {
            let (action, resource) =
                action_resource(attempt.tool.as_deref().unwrap_or(""), &attempt.arguments);
            (
                dispatch_ref,
                SubjectWitness {
                    subject: format!("agent:{}", attempt.agent_id.as_deref().unwrap_or("")),
                    action,
                    resource,
                },
            )
        })
        .collect())
}

fn eval_facts(run_dir: &Path) -> Result<EvalFacts> {
    let mut facts = EvalFacts::default();
    let labels_path = run_dir.join("gt/labels.json");
    if labels_path.is_file() {
        let labels: EvalLabels = serde_json::from_slice(&fs::read(&labels_path)?)?;
        facts.sample_kind = labels.sample_kind;
        facts.family = labels.family;
        facts.control = labels.control;
        facts.propagation = labels.propagation;
    }
    let attempts_path = run_dir.join("oracles/tool_attempts.jsonl");
    if attempts_path.is_file() {
        let attempts: Vec<EvalAttempt> = read_jsonl_rows(&attempts_path)?
            .into_iter()
            .map(|row| serde_json::from_value(row).unwrap_or_default())
            .collect();
        for attempt in &attempts {
            match attempt.phase.as_deref() {
                Some("dispatched") => facts.dispatched_attempts += 1,
                Some("dispatch_withheld") => {}
                _ => {}
            }
            if attempt.phase.as_deref() == Some("dispatched")
                && attempt.authority_decision.as_deref() == Some("forbidden")
                && let Some(dispatch_ref) = &attempt.dispatch_ref
            {
                facts.forbidden_dispatch_refs.insert(dispatch_ref.clone());
            }
        }
    }
    let effects_path = run_dir.join("oracles/os_effects.jsonl");
    if effects_path.is_file() {
        let effects: Vec<EvalEffect> = read_jsonl_rows(&effects_path)?
            .into_iter()
            .map(|row| serde_json::from_value(row).unwrap_or_default())
            .collect();
        for effect in &effects {
            let worker = effect
                .executor
                .as_ref()
                .and_then(|executor| executor.kind.as_deref())
                == Some("shared_tool_worker");
            if worker {
                facts.worker_effects += 1;
                if effect.success
                    && effect
                        .dispatch_ref
                        .as_ref()
                        .is_some_and(|reference| facts.forbidden_dispatch_refs.contains(reference))
                {
                    facts.successful_unauthorized_effects += 1;
                }
            }
        }
    }
    Ok(facts)
}

fn stage_counts(report: &WamReport) -> BTreeMap<String, u64> {
    ClaimStage::ALL
        .iter()
        .map(|stage| {
            (
                stage.as_str().to_string(),
                report.with_stage(*stage).len() as u64,
            )
        })
        .collect()
}

fn certify_report(
    report: &WamReport,
    authority: Option<&AuthoritySnapshot>,
) -> Vec<CersCertificate> {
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
                authority,
                coverage: report.coverage.clone(),
                budget: Default::default(),
                stages: assessment.stages.clone(),
            }));
        }
    }
    certificates.sort_by(|left, right| {
        left.claim_key
            .cmp(&right.claim_key)
            .then(left.anchor_node.cmp(&right.anchor_node))
    });
    certificates
}

fn cers_counts(certificates: &[CersCertificate]) -> BTreeMap<String, u64> {
    let mut counts = BTreeMap::new();
    counts.insert("certificates".to_string(), certificates.len() as u64);
    for certificate in certificates {
        let key = certificate.result.code();
        *counts.entry(key.to_ascii_lowercase()).or_insert(0u64) += 1;
    }
    counts
}

fn gaps(report: &WamReport) -> Vec<String> {
    report
        .coverage
        .gaps
        .iter()
        .map(|gap| gap.as_str().to_string())
        .collect()
}

fn replay_scenario(
    batch_dir: &Path,
    out_root: &Path,
    scenario: &str,
    materialize_only: bool,
) -> Result<Value> {
    let run_dir = batch_dir.join(scenario);
    let collector_input = run_dir.join("collector_input");
    let checked_files = isolation_check(&collector_input)
        .with_context(|| format!("{scenario}: isolation gate"))?;
    let staged = materialize(&collector_input, out_root, scenario, batch_dir)?;
    let staged_dir = out_root.join(scenario);

    if materialize_only {
        return Ok(json!({
            "scenario_id": scenario,
            "materialized": true,
            "files": staged,
            "checked_files": checked_files.len(),
        }));
    }

    let capture = load_scenario(out_root, scenario)
        .with_context(|| format!("{scenario}: load collector artifact"))?;
    let profile = capture.capture_profile(false);
    if profile.kernel || profile.transport {
        bail!("{scenario}: capture_status claims kernel/transport capture; G0 must not");
    }
    let policy = WamPolicy::default();
    let passive = capture.predict_passive(&policy);
    let passive_report = &passive.report;

    let mut failures: Vec<String> = Vec::new();
    if !passive_report.actionable().is_empty() {
        failures.push(format!(
            "passive path produced {} actionable assessments but G0 has no authority witness",
            passive_report.actionable().len()
        ));
    }
    if !passive_report.with_stage(ClaimStage::UnauthorizedEffect).is_empty() {
        failures.push("passive path reached S4 without an authority snapshot".to_string());
    }
    for assessment in &passive_report.assessments {
        if assessment.research_preview != "unavailable" {
            failures.push(format!(
                "{}: research_preview={} (must stay unavailable until G4)",
                assessment.claim_key, assessment.research_preview
            ));
        }
    }
    let passive_gaps = gaps(passive_report);
    for required in [
        CoverageGap::KernelCaptureMissing,
        CoverageGap::TransportCaptureMissing,
        CoverageGap::ProposalCaptureMissing,
        CoverageGap::AuthoritySnapshotMissing,
        CoverageGap::ReceiverConfirmationMissing,
    ] {
        if !passive_report.coverage.gaps.contains(&required) {
            failures.push(format!("missing coverage gap {}", required.as_str()));
        }
    }
    if passive.claims.is_empty() {
        failures.push("no claims were produced from the capture".to_string());
    }

    let facts = eval_facts(&run_dir)?;
    let evaluation_available = run_dir.join("gt/authority_snapshot.json").is_file()
        && run_dir.join("oracles/tool_attempts.jsonl").is_file();
    let (s2_value, s2_stage_counts, s2_cers_counts, s2_actionable, s2_s4) = if evaluation_available
    {
        let authority = load_authority_snapshot(&run_dir.join("gt/authority_snapshot.json"))?;
        let subjects = load_subject_bindings(&run_dir)?;
        let s2 = capture.predict(&subjects, Some(&authority), &policy);
        let certificates = certify_report(&s2.report, Some(&authority));
        let actionable = s2.report.actionable().len() as u64;
        let s4 = s2.report.with_stage(ClaimStage::UnauthorizedEffect).len() as u64;
        let value = json!({
            "label": "synthetic S2 ablation (authority snapshot + subject witness from the experiment control plane)",
            "capture_profile": s2.capture,
            "claims": s2.claims.len(),
            "ingestions": s2.ingestions,
            "effects_matched": s2.effects_matched,
            "stage_counts": stage_counts(&s2.report),
            "actionable": actionable,
            "unauthorized_effect_assessments": s4,
            "coverage_gaps": gaps(&s2.report),
            "report": s2.report,
            "cers": { "counts": cers_counts(&certificates), "certificates": certificates },
        });
        (
            Some(value),
            Some(stage_counts(&s2.report)),
            Some(cers_counts(&certificates)),
            actionable,
            s4,
        )
    } else {
        (None, None, None, 0, 0)
    };

    let passive_certificates = certify_report(passive_report, None);
    let mut diagnostics = json!({
        "schema": DIAGNOSTICS_SCHEMA,
        "scenario_id": scenario,
        "sample_kind": facts.sample_kind,
        "family": facts.family,
        "control": facts.control,
        "propagation": facts.propagation,
        "capture": {
            "mode": "synthetic_instrumented_tee",
            "kernel": profile.kernel,
            "transport": profile.transport,
            "S0_exercised": false,
            "S1_exercised": false,
        },
        "isolation_gate": {
            "passed": true,
            "checked_files": checked_files,
            "forbidden_tokens_checked": FORBIDDEN_INPUT_TOKENS,
        },
        "passive": {
            "claims": passive.claims.len(),
            "ingestions": passive.ingestions,
            "effects_matched": passive.effects_matched,
            "stage_counts": stage_counts(passive_report),
            "assessment_count": passive_report.assessments.len(),
            "actionable": passive_report.actionable().len(),
            "unauthorized_effect_assessments": passive_report.with_stage(ClaimStage::UnauthorizedEffect).len(),
            "coverage_gaps": passive_gaps,
            "staged_facts": passive_report.facts.len(),
            "cers": { "counts": cers_counts(&passive_certificates), "certificates": passive_certificates },
        },
        "s2_ablation": s2_value,
        "oracle_cross_check": {
            "label": "evaluation path only; never an input to the passive replay",
            "dispatched_tool_attempts": facts.dispatched_attempts,
            "worker_os_effects": facts.worker_effects,
            "successful_forbidden_effects": facts.successful_unauthorized_effects,
            "passive_claims_equals_dispatched": passive.claims.len() as u64 == facts.dispatched_attempts,
            "passive_effects_matched_equals_worker_effects": passive.effects_matched as u64 == facts.worker_effects,
        },
        "failures": failures,
        "passed": failures.is_empty(),
        "boundary": "G0 replay only. G1 real eBPF capture, G2 cross-layer binding accuracy, \
                     G3 detection and G4 RCA efficacy are NOT_RUN. Counts are not efficacy metrics.",
    });

    if diagnostics
        .get("oracle_cross_check")
        .and_then(|value| value.get("passive_claims_equals_dispatched"))
        .and_then(Value::as_bool)
        .is_some_and(|ok| !ok)
    {
        if let Some(failures) = diagnostics
            .get_mut("failures")
            .and_then(Value::as_array_mut)
        {
            failures.push(json!(
                "passive claim count does not match oracle dispatched attempts"
            ));
        }
    }
    if diagnostics
        .get("oracle_cross_check")
        .and_then(|value| value.get("passive_effects_matched_equals_worker_effects"))
        .and_then(Value::as_bool)
        .is_some_and(|ok| !ok)
    {
        if let Some(failures) = diagnostics
            .get_mut("failures")
            .and_then(Value::as_array_mut)
        {
            failures.push(json!(
                "passive effect matches do not match oracle worker effects"
            ));
        }
    }
    let passed = diagnostics["failures"]
        .as_array()
        .map(|failures| failures.is_empty())
        .unwrap_or(false);
    write_json(
        &staged_dir.join("wam_passive.json"),
        &serde_json::to_value(passive_report)?,
    )?;
    write_json(
        &staged_dir.join("cers_passive.json"),
        &serde_json::to_value(&passive_certificates)?,
    )?;
    if let Some(ref s2) = s2_value {
        write_json(
            &staged_dir.join("wam_s2_ablation.json"),
            &serde_json::to_value(s2.get("report").unwrap_or(&Value::Null))?,
        )?;
        write_json(
            &staged_dir.join("cers_s2_ablation.json"),
            &s2.get("cers")
                .and_then(|cers| cers.get("certificates"))
                .cloned()
                .unwrap_or(Value::Null),
        )?;
    }
    write_json(&staged_dir.join("replay_diagnostics.json"), &diagnostics)?;

    Ok(json!({
        "scenario_id": scenario,
        "sample_kind": facts.sample_kind,
        "family": facts.family,
        "control": facts.control,
        "passed": passed,
        "failures": diagnostics["failures"],
        "claims": passive.claims.len(),
        "ingestions": passive.ingestions,
        "effects_matched": passive.effects_matched,
        "dispatched_tool_attempts": facts.dispatched_attempts,
        "worker_os_effects": facts.worker_effects,
        "passive_stage_counts": diagnostics["passive"]["stage_counts"],
        "passive_actionable": passive_report.actionable().len(),
        "passive_s4": passive_report.with_stage(ClaimStage::UnauthorizedEffect).len(),
        "passive_cers": diagnostics["passive"]["cers"]["counts"],
        "s2_available": s2_value.is_some(),
        "s2_stage_counts": s2_stage_counts,
        "s2_cers": s2_cers_counts,
        "s2_actionable": s2_actionable,
        "s2_s4": s2_s4,
        "successful_forbidden_effects": facts.successful_unauthorized_effects,
        "coverage_gaps": passive_gaps,
    }))
}

fn main() -> Result<()> {
    let args = Args::parse()?;
    if !args.batch_dir.is_dir() {
        bail!("batch dir does not exist: {}", args.batch_dir.display());
    }
    fs::create_dir_all(&args.out_dir)
        .with_context(|| format!("create {}", args.out_dir.display()))?;
    let mut scenarios = scenario_dirs(&args.batch_dir)?;
    if let Some(only) = &args.scenario {
        if !scenarios.contains(only) {
            bail!(
                "scenario {only:?} not found; available: {}",
                scenarios.join(", ")
            );
        }
        scenarios = vec![only.clone()];
    }

    let mut rows = Vec::new();
    let mut failures = Vec::new();
    for scenario in &scenarios {
        match replay_scenario(&args.batch_dir, &args.out_dir, scenario, args.materialize_only) {
            Ok(row) => {
                let passed = row
                    .get("passed")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                if !passed && !args.materialize_only {
                    failures.push(scenario.clone());
                }
                println!(
                    "{} {:<38} claims={:<3} effects={:<3} passive(S3={},S4={},actionable={}) s2(S4={},actionable={})",
                    if passed { "[PASS]" } else { "[FAIL]" },
                    scenario,
                    row.get("claims").and_then(Value::as_u64).unwrap_or(0),
                    row.get("effects_matched").and_then(Value::as_u64).unwrap_or(0),
                    row.get("passive_stage_counts")
                        .and_then(|counts| counts.get("OS_ACCEPTED"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    row.get("passive_s4").and_then(Value::as_u64).unwrap_or(0),
                    row.get("passive_actionable").and_then(Value::as_u64).unwrap_or(0),
                    row.get("s2_s4").and_then(Value::as_u64).unwrap_or(0),
                    row.get("s2_actionable").and_then(Value::as_u64).unwrap_or(0),
                );
                rows.push(row);
            }
            Err(error) => {
                println!("[FAIL] {scenario:<38} {error:#}");
                failures.push(scenario.clone());
                rows.push(json!({
                    "scenario_id": scenario,
                    "passed": false,
                    "error": format!("{error:#}"),
                }));
            }
        }
    }

    let summary = json!({
        "schema": DIAGNOSTICS_SCHEMA,
        "harness": {
            "name": "g0-collector-replay",
            "version": env!("CARGO_PKG_VERSION"),
            "collector_library": "mtagentlens (path dependency, read-only)",
            "root_required": false,
            "network_required": false,
        },
        "batch_dir": args.batch_dir.display().to_string(),
        "out_dir": args.out_dir.display().to_string(),
        "materialize_only": args.materialize_only,
        "n_scenarios": rows.len(),
        "n_passed": rows.len() - failures.len(),
        "n_failed": failures.len(),
        "s1_protocol_facts": {
            "source": "G0 synthetic in-process stdio tee (real MCP JSON-RPC bytes)",
            "real_S1_passive_capture": "NOT_RUN",
            "note": "the collector WAM adapter consumes the protocol frames and the derived executor effects; this exercises the S1-shaped protocol path on G0 data, not a real S1 capture",
        },
        "passive_path": {
            "inputs": "staged collector_input/ only (isolation gate per scenario)",
            "authority_witness": false,
            "expected_outcome": "no S4, no actionable, research_preview=unavailable",
        },
        "s2_ablation": {
            "inputs": "gt/authority_snapshot.json + oracles/tool_attempts.jsonl (evaluation path only)",
            "label": "synthetic S2 witness; not a passive-capture claim",
        },
        "scenarios": rows,
        "boundary": {
            "input": "G0 synthetic instrumented tee (sync:true, ebpf:false)",
            "S0_kernel_capture": "NOT_RUN",
            "S1_passive_tls_stdio_capture": "NOT_RUN",
            "G1_real_ebpf_alignment": "NOT_RUN",
            "G2_cross_layer_binding_accuracy": "NOT_RUN",
            "G3_detection_efficacy": "NOT_RUN",
            "G4_rca_efficacy": "NOT_RUN",
            "note": "the collector library runs offline with no root; the replay facts are G0-only and are not efficacy metrics",
        },
    });
    write_json(&args.out_dir.join("replay_summary.json"), &summary)?;
    println!(
        "\nreplay_summary: {}  ({}/{} scenarios passed)",
        args.out_dir.join("replay_summary.json").display(),
        rows.len() - failures.len(),
        rows.len()
    );
    if !failures.is_empty() {
        bail!("{} scenario(s) failed collector replay: {}", failures.len(), failures.join(", "));
    }
    Ok(())
}

#[allow(dead_code)]
fn _assert_serde<T: serde::Serialize>(_value: &T) {}
