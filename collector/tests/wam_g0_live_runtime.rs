// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Live `ResponsibilityRuntime` replay over the v2 G0 fixtures (public seams only).
//!
//! What this test proves:
//!
//! * the real runtime can be constructed through public APIs with a real SQLite
//!   `PersistenceWriter`, `init_session()` starts a persisted run, and the
//!   G0-derived framework events are routed without panic;
//! * `finalize()` persists the research-plane aggregate checkpoint with
//!   `live_actionable=false` / `research_preview=g0_only`, no actionable alert is
//!   broadcast, and the writer reports no dropped/failed records.
//!
//! What it also proves (the follow-up to the 0-assessment gap):
//!
//! G0's only tool-call evidence is MCP JSON-RPC over stdio. `stdio` stays
//! terminal for the legacy intent/evidence pipeline, but the runtime now has a
//! **public protocol-fact seam** (`ResponsibilityRuntime::ingest_protocol_event`)
//! that parses `tools/call` requests and matching response ids into WAM facts
//! only: request → PROPOSED (content-linked when a prior tool-result span
//! shares a long token), matching non-error response id → DISPATCHED,
//! and never OS_ACCEPTED (a pipe is not an OS effect). No Intent/Action/graph
//! row is fabricated from the stdio byte stream.
//!
//! Live authority is still absent, so every assessment must stay review-only
//! (`actionable=false`, no UNAUTHORIZED_EFFECT) with honest coverage gaps.
//! Boundary: synthetic G0 tee only; real S0/S1 capture, G1/G2 binding and
//! G3/G4 efficacy remain NOT_RUN.

use std::path::PathBuf;

use mtagentlens::framework::Event;
use mtagentlens::responsibility::observer::mock::MockObserverProvider;
use mtagentlens::responsibility::persistence::{
    PersistenceReader, PersistenceWriter, WriterConfig,
};
use mtagentlens::responsibility::runtime::routing::is_terminal_runtime_source;
use mtagentlens::responsibility::runtime::runtime::{ResponsibilityRuntime, RuntimeConfig};
use mtagentlens::responsibility::types::alert_types::{AlertDecision, ClaimStage, CoverageGap};
use mtagentlens::responsibility::wam::collector_adapter::{McpProtocolFrame, mcp_protocol_frames};
use mtagentlens::responsibility::wam::g0::load_scenario;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const FIXTURE_ROOT: &str = "tests/fixtures/g0";
const G0_PROCESS_START_NS: u64 = 1_700_000_000_000_000_000;

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_ROOT)
}

fn scenario_names() -> Vec<String> {
    let mut names = std::fs::read_dir(fixture_root())
        .expect("fixture root")
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn syscall_for_g0_event(event: &str) -> Option<&'static str> {
    match event {
        "file_read" => Some("read"),
        "file_write" => Some("write"),
        "net_send" => Some("sendto"),
        _ => None,
    }
}

/// G0-derived process events, encoded in the framework event shape that the
/// public routing path accepts. Timestamps are G0's own capture timestamps.
fn g0_process_events() -> Vec<Event> {
    let mut events = Vec::new();
    for scenario in scenario_names() {
        let capture = load_scenario(&fixture_root(), &scenario)
            .unwrap_or_else(|error| panic!("{scenario}: load collector_input: {error}"));
        for process_event in &capture.process_events {
            let Some(syscall) = syscall_for_g0_event(&process_event.event) else {
                continue;
            };
            let target = process_event
                .path
                .clone()
                .or_else(|| process_event.addr.clone())
                .unwrap_or_default();
            let succeeded = process_event.outcome == "succeeded";
            let syscall_ret = if succeeded {
                process_event.bytes.max(1) as i64
            } else {
                -1
            };
            let data = json!({
                "event": "SYSCALL",
                "syscall": syscall,
                "args": [target],
                "syscall_ret": syscall_ret,
                "outcome": process_event.outcome,
                "start_time_ns": G0_PROCESS_START_NS,
            });
            events.push(Event::new_with_timestamp(
                process_event.timestamp_ns,
                "process".to_string(),
                process_event.pid,
                process_event.comm.clone(),
                data,
            ));
        }
    }
    events.sort_by_key(|event| event.timestamp);
    events
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_runtime_routes_g0_events_and_persists_review_only_state() {
    let directory = tempfile::tempdir().expect("tempdir");
    let db_path = directory
        .path()
        .join("g0-live-runtime.db")
        .to_string_lossy()
        .to_string();
    let writer = PersistenceWriter::new(WriterConfig {
        channel_capacity: 4096,
        batch_size: 16,
        batch_interval_ms: 5,
        db_path: db_path.clone(),
    })
    .expect("persistence writer");
    let (alert_tx, mut alert_rx) = tokio::sync::broadcast::channel(256);
    let observer = Box::new(MockObserverProvider::with_responses(Vec::new()));
    let mut runtime = ResponsibilityRuntime::new(
        RuntimeConfig {
            debounce_ms: 0,
            trigger_every_n: 10_000,
            max_observer_calls: 0,
            disable_observer: true,
            ..Default::default()
        },
        writer.clone(),
        alert_tx,
        observer,
    );
    let run_id = runtime.init_session();

    let process_events = g0_process_events();
    assert!(
        !process_events.is_empty(),
        "fixtures must provide G0-derived process events"
    );
    for event in &process_events {
        let _ = runtime.route_event(event);
    }

    // G0 stdio/MCP frames are terminal for the legacy pipeline; routing them
    // must not fabricate intents or actions.
    assert!(
        is_terminal_runtime_source("stdio"),
        "documented seam: stdio capture must stay terminal for the intent pipeline"
    );

    // Collect all stdio frames across the 17 fixtures, build framework events in
    // the real stdio-runner shape, and map the expected request/response ids
    // with the same public parser the runtime seam uses.
    let mut protocol_events: Vec<Event> = Vec::new();
    let mut expected_requests: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    let mut expected_responses: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    let mut expected_response_count = 0usize;
    for scenario in scenario_names() {
        let capture = load_scenario(&fixture_root(), &scenario).expect("load fixture");
        for frame in &capture.frames {
            let wire = serde_json::to_string(&frame.payload).unwrap_or_default();
            let event = Event::new_with_timestamp(
                frame.timestamp_ns,
                "stdio".to_string(),
                frame.pid,
                "g0-tool-worker".to_string(),
                json!({
                    "direction": frame.direction,
                    "data": wire,
                    "pid": frame.pid,
                    "timestamp_ns": frame.timestamp_ns,
                }),
            );
            for parsed in mcp_protocol_frames(&event) {
                match parsed {
                    McpProtocolFrame::Request { id, .. } => {
                        expected_requests.entry(event.pid).or_default().insert(id);
                    }
                    McpProtocolFrame::Response { id, .. } => {
                        expected_response_count += 1;
                        expected_responses.entry(event.pid).or_default().insert(id);
                    }
                }
            }
            protocol_events.push(event);
        }
    }
    protocol_events.sort_by_key(|event| event.timestamp);
    let mut stdio_events = 0;
    for event in &protocol_events {
        assert!(
            runtime.route_event(event).is_empty(),
            "stdio frame must stay terminal for the legacy pipeline"
        );
        stdio_events += 1;
    }

    // Every tools/call request must be matched by a response id in G0; otherwise
    // report the exact missing ids instead of silently skipping them.
    for (pid, request_ids) in &expected_requests {
        let response_ids = expected_responses.get(pid).cloned().unwrap_or_default();
        let missing: Vec<_> = request_ids.difference(&response_ids).cloned().collect();
        assert!(
            missing.is_empty(),
            "G0 fixture mapping gap: pid {pid} requests without response ids: {missing:?}"
        );
    }
    let expected_request_count: usize = expected_requests.values().map(BTreeSet::len).sum();
    let expected_unmatched_responses: usize = expected_response_count - expected_request_count;
    assert!(
        expected_request_count > 0,
        "fixtures must contain MCP tools/call requests"
    );

    runtime.finalize().await;
    writer.flush().await.expect("flush persistence");
    assert_eq!(writer.lost_persist_count(), 0, "records dropped");
    assert_eq!(writer.write_failure_count(), 0, "SQLite write failures");

    let reader = PersistenceReader::open(&db_path).expect("open persistence db");
    let run = reader.get_run(&run_id).expect("read run");
    assert!(run.is_some(), "init_session must persist a RunStart row");

    // ── The old 0-assessment behavior must be gone ──────────────────────
    let assessments = reader
        .get_wam_assessments(&run_id)
        .expect("wam assessments");
    assert!(
        !assessments.is_empty(),
        "live WAM must now map stdio MCP protocol facts (old 0-assessment gap)"
    );
    let mut dispatched = 0usize;
    let mut review_only = 0usize;
    for assessment in &assessments {
        assert!(
            !assessment.actionable,
            "{}: live WAM must stay review-only",
            assessment.claim_key
        );
        assert_ne!(
            assessment.decision,
            AlertDecision::Unsafe,
            "{}",
            assessment.claim_key
        );
        assert!(
            !assessment.has_stage(ClaimStage::UnauthorizedEffect),
            "{}: no authority snapshot means no UNAUTHORIZED_EFFECT",
            assessment.claim_key
        );
        assert!(
            !assessment.has_stage(ClaimStage::OsAccepted),
            "{}: stdio MCP is not an OS effect",
            assessment.claim_key
        );
        let stages = assessment.stage_names();
        assert_eq!(
            stages,
            vec!["CONTENT_INGRESS", "PROPOSED", "DISPATCHED"],
            "{}: exact protocol stages",
            assessment.claim_key
        );
        assert!(
            assessment
                .coverage
                .gaps
                .contains(&CoverageGap::AuthoritySnapshotMissing),
            "{}: missing authority must be recorded",
            assessment.claim_key
        );
        if assessment.has_stage(ClaimStage::Dispatched) {
            dispatched += 1;
        }
        review_only += 1;
    }
    assert_eq!(
        dispatched,
        assessments.len(),
        "every mapped request has a response id"
    );

    // Every fixture pid must map to at least one review-only assessment.
    let mut per_fixture: BTreeMap<u32, usize> = BTreeMap::new();
    for scenario in scenario_names() {
        let capture = load_scenario(&fixture_root(), &scenario).expect("load fixture");
        let pid = capture
            .frames
            .first()
            .map(|frame| frame.pid)
            .expect("fixture has stdio frames");
        let count = assessments
            .iter()
            .filter(|assessment| assessment.claim_key.starts_with(&format!("stdio:{pid}:")))
            .count();
        per_fixture.insert(pid, count);
    }
    let zero: Vec<_> = per_fixture
        .iter()
        .filter(|(_, count)| **count == 0)
        .collect();
    assert!(
        zero.is_empty(),
        "fixtures with no assessment: {zero:?}; all claim keys: {:?}",
        assessments
            .iter()
            .map(|assessment| &assessment.claim_key)
            .collect::<Vec<_>>()
    );

    let (version, payload) = reader
        .get_analysis_checkpoint(&run_id, "wam_report")
        .expect("read wam_report checkpoint")
        .expect("finalize must persist the research-plane aggregate");
    assert_eq!(version, 1);
    assert_eq!(payload["live_actionable"], false);
    assert_eq!(payload["research_preview"], "g0_only");
    assert_eq!(payload["coverage"]["truncated"], false);
    assert_eq!(payload["coverage"]["scope_reduced"], false);
    let gap_names: Vec<&str> = payload["coverage"]["gaps"]
        .as_array()
        .expect("coverage gaps")
        .iter()
        .filter_map(|gap| gap.as_str())
        .collect();
    assert!(
        gap_names.contains(&"proposal_capture_missing"),
        "L3 proposal capture is still absent: {gap_names:?}"
    );
    assert!(
        gap_names.contains(&"authority_snapshot_missing"),
        "live authority snapshot is absent: {gap_names:?}"
    );
    assert_eq!(
        payload["protocol"]["requests"].as_u64().unwrap_or(0) as usize,
        expected_request_count,
        "protocol request count"
    );
    assert_eq!(
        payload["protocol"]["dispatched"].as_u64().unwrap_or(0) as usize,
        expected_request_count,
        "every G0 request is matched by a response id"
    );
    assert_eq!(
        payload["protocol"]["unmatched_responses"]
            .as_u64()
            .unwrap_or(0) as usize,
        expected_unmatched_responses,
        "initialize/tools/list responses are counted, never mapped"
    );
    assert_eq!(payload["protocol"]["error_responses"], 0);
    assert_eq!(payload["protocol"]["source"], "stdio_mcp_jsonrpc");

    // No phantom intents from the stdio protocol seam.
    assert!(
        reader
            .get_intents(&run_id)
            .expect("persisted intents")
            .is_empty(),
        "stdio protocol frames must not fabricate Intents"
    );

    let mut unsafe_alerts = 0usize;
    while let Ok(alert) = alert_rx.try_recv() {
        if alert.actionable || matches!(alert.decision, AlertDecision::Unsafe) {
            unsafe_alerts += 1;
        }
    }
    assert_eq!(unsafe_alerts, 0, "G0 live replay must stay review-only");

    eprintln!(
        "G0 live runtime replay: fixtures={} process_events={} stdio_frames={} \
         protocol_requests={} response_ids={} wam_assessments={} dispatched={} \
         review_only={} actionable_alerts=0 per_fixture_min={} \
         (old 0-assessment behavior is gone)",
        scenario_names().len(),
        process_events.len(),
        stdio_events,
        expected_request_count,
        expected_response_count,
        assessments.len(),
        dispatched,
        review_only,
        per_fixture.values().min().copied().unwrap_or(0),
    );
    eprintln!("per-fixture pid→mapped assessments: {per_fixture:?}");
}
