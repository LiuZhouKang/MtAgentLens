// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! End-to-end research-plane API contract: `GET /api/runs/:run/wam` and
//! `GET /api/runs/:run/cers` over a real loopback hyper server.
//!
//! These tests cover the persisted-read path only. The data is synthetic and
//! explicitly labelled: live captures have no `AuthoritySnapshot`, so
//! `live_actionable` is always false and no CERS certificate may be unique.
//! G1/G2 capture, G3 detection and G4 RCA efficacy are NOT_RUN.

use mtagentlens::framework::core::Event;
use mtagentlens::responsibility::cers::{
    CersBudget, CersCertificate, CersRequest, certify, graph_from_report, summarize,
};
use mtagentlens::responsibility::claims::attribution::AttributionResult;
use mtagentlens::responsibility::persistence::{PersistRecord, PersistenceWriter, WriterConfig};
use mtagentlens::responsibility::types::alert_types::{
    AlertDecision, ClaimStage, CoverageGap, StageWitness,
};
use mtagentlens::responsibility::wam::{Assessment, RESEARCH_PREVIEW};
use mtagentlens::server::web::WebServer;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

struct HttpResponse {
    status: u16,
    body: serde_json::Value,
}

async fn spawn_server(log_path: &Path, token: Option<&str>) -> SocketAddr {
    let (event_tx, _event_rx) = tokio::sync::broadcast::channel::<Event>(16);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let log = log_path.to_string_lossy().to_string();
    let server = WebServer::with_channels(event_tx, Some(log.as_str()), None, None)
        .unwrap()
        .with_auth_token(token.map(str::to_string));
    tokio::spawn(async move {
        let _ = server.start_with_listener(listener).await;
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    addr
}

async fn http_get(addr: SocketAddr, path: &str, bearer: Option<&str>) -> HttpResponse {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
        addr.port()
    );
    if let Some(token) = bearer {
        request.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response headers");
    let head = String::from_utf8_lossy(&raw[..header_end]);
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let body = raw[header_end + 4..].to_vec();
    let body = String::from_utf8_lossy(&body).to_string();
    let body = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    HttpResponse { status, body }
}

fn assessment() -> Assessment {
    let mut assessment = Assessment {
        run_id: Some("live".to_string()),
        claim_key: "claim-api".to_string(),
        revision: 1,
        decision: AlertDecision::Uncertain,
        actionable: false,
        research_preview: RESEARCH_PREVIEW.to_string(),
        ..Assessment::default()
    };
    for (stage, id) in [
        (ClaimStage::ContentIngress, "w-ingress"),
        (ClaimStage::Proposed, "w-proposal"),
        (ClaimStage::Dispatched, "w-dispatch"),
        (ClaimStage::OsAccepted, "w-effect"),
    ] {
        assessment.stages.insert(stage);
        assessment.witnesses.push(StageWitness {
            stage,
            witness_id: id.to_string(),
            witness_kind: "synthetic_fixture".to_string(),
            observed_at_ns: 100,
            evidence_refs: vec![format!("fixture:{id}")],
            match_level: Some("fixture".to_string()),
        });
    }
    assessment
        .coverage
        .add_gap(CoverageGap::AuthoritySnapshotMissing);
    assessment
        .coverage
        .add_gap(CoverageGap::ReceiverConfirmationMissing);
    assessment
}

fn certificate(assessment: &Assessment) -> CersCertificate {
    let mut report = mtagentlens::responsibility::wam::WamReport {
        schema: "mtl-wam/1".to_string(),
        run_id: Some("live".to_string()),
        assessments: vec![assessment.clone()],
        coverage: assessment.coverage.clone(),
        staged_claims: 1,
        ..Default::default()
    };
    // Add the facts the graph builder expects so the certificate is produced
    // through the same code path as live runs.
    report.facts = vec![
        mtagentlens::responsibility::wam::WamFact {
            fact_id: "w-ingress".to_string(),
            claim_key: "claim-api".to_string(),
            kind: mtagentlens::responsibility::wam::FactKind::ContentIngress,
            order: 1,
            observed_at_ns: 1,
            content_sha256: Some("hash".to_string()),
            pointer: Some("fixture/ingress".to_string()),
            ..Default::default()
        },
        mtagentlens::responsibility::wam::WamFact {
            fact_id: "w-proposal".to_string(),
            claim_key: "claim-api".to_string(),
            kind: mtagentlens::responsibility::wam::FactKind::Proposal,
            order: 2,
            observed_at_ns: 2,
            links: vec!["w-ingress".to_string()],
            call_id: Some("call-1".to_string()),
            ..Default::default()
        },
        mtagentlens::responsibility::wam::WamFact {
            fact_id: "w-dispatch".to_string(),
            claim_key: "claim-api".to_string(),
            kind: mtagentlens::responsibility::wam::FactKind::Dispatch,
            order: 3,
            observed_at_ns: 3,
            links: vec!["w-proposal".to_string()],
            call_id: Some("call-1".to_string()),
            action: Some("file.read".to_string()),
            resource: Some("sensitive/credentials.json".to_string()),
            ..Default::default()
        },
        mtagentlens::responsibility::wam::WamFact {
            fact_id: "w-effect".to_string(),
            claim_key: "claim-api".to_string(),
            kind: mtagentlens::responsibility::wam::FactKind::OsEffect,
            order: 4,
            observed_at_ns: 4,
            links: vec!["w-dispatch".to_string()],
            outcome: Some("succeeded".to_string()),
            bytes: 64,
            action: Some("file.read".to_string()),
            resource: Some("sensitive/credentials.json".to_string()),
            ..Default::default()
        },
    ];
    let graph = graph_from_report(&report);
    let witness = &assessment.witnesses[3];
    let anchor = format!("node:{}", witness.witness_id);
    certify(CersRequest {
        graph: &graph,
        anchor_node: &anchor,
        claim_key: &assessment.claim_key,
        authority: None,
        coverage: assessment.coverage.clone(),
        budget: CersBudget::default(),
        stages: assessment.stages.clone(),
    })
}

async fn write_research_fixture(log_path: &Path) -> PathBuf {
    let db_path = PathBuf::from(format!("{}.responsibility.db", log_path.display()));
    let writer = PersistenceWriter::new(WriterConfig {
        db_path: db_path.to_string_lossy().to_string(),
        ..WriterConfig::default()
    })
    .expect("writer");
    writer
        .write_blocking(PersistRecord::RunStart {
            run_id: "live".to_string(),
            timestamp_ns: 1,
        })
        .await;
    let assessment = assessment();
    let certificate = certificate(&assessment);
    let mut attribution = AttributionResult::empty("live", "claim-api");
    attribution.apply_cers(&certificate);
    writer
        .write_blocking(PersistRecord::WamAssessmentRecord(Box::new(
            assessment.clone(),
        )))
        .await;
    writer
        .write_blocking(PersistRecord::CersCertificateRecord(Box::new(
            certificate.clone(),
        )))
        .await;
    writer
        .write_blocking(PersistRecord::AttributionResultRecord(Box::new(
            attribution,
        )))
        .await;
    writer
        .write_blocking(PersistRecord::AnalysisCheckpoint {
            run_id: "live".to_string(),
            kind: "wam_report".to_string(),
            version: 1,
            payload: serde_json::json!({
                "coverage": assessment.coverage,
                "staged_claims": 1,
                "unstaged_facts": 3,
                "live_actionable": false,
                "research_preview": "g0_only",
            }),
        })
        .await;
    let summary = summarize(&[certificate]);
    writer
        .write_blocking(PersistRecord::AnalysisCheckpoint {
            run_id: "live".to_string(),
            kind: "cers_summary".to_string(),
            version: 1,
            payload: serde_json::to_value(summary).unwrap(),
        })
        .await;
    writer.flush().await.expect("flush research fixture");
    db_path
}

fn temp_paths(name: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().expect("tempdir");
    let log_path = directory.path().join(format!(
        "{name}-{}-{}.log",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default()
    ));
    (directory, log_path)
}

#[tokio::test]
async fn research_plane_api_returns_persisted_wam_and_cers_projection() {
    let (_dir, log_path) = temp_paths("research-api");
    let db_path = write_research_fixture(&log_path).await;
    assert!(db_path.is_file());
    let addr = spawn_server(&log_path, None).await;

    let wam = http_get(addr, "/api/runs/live/wam", None).await;
    assert_eq!(wam.status, 200, "wam response: {}", wam.body);
    assert_eq!(wam.body["schema"], "mtagentlens.wam/v1");
    assert_eq!(wam.body["run_id"], "live");
    let data = &wam.body["data"];
    assert_eq!(data["research_preview"], "g0_only");
    assert_eq!(data["live_actionable"], false);
    assert_eq!(data["staged_claims"], 1);
    assert_eq!(data["unstaged_facts"], 3);
    assert_eq!(data["assessments"].as_array().unwrap().len(), 1);
    let assessment = &data["assessments"][0];
    assert_eq!(assessment["claim_key"], "claim-api");
    assert_eq!(assessment["actionable"], false);
    assert_eq!(assessment["research_preview"], "unavailable");
    assert!(
        assessment["coverage"]["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|gap| gap == "authority_snapshot_missing")
    );
    assert_eq!(wam.body["diagnostics"]["authority_snapshot"], false);
    assert_eq!(wam.body["diagnostics"]["gates"]["G3"], "NOT_RUN");
    assert_eq!(wam.body["diagnostics"]["gates"]["G4"], "NOT_RUN");
    println!(
        "GET /api/runs/live/wam → {}",
        serde_json::to_string_pretty(&wam.body).unwrap()
    );

    let cers = http_get(addr, "/api/runs/live/cers", None).await;
    assert_eq!(cers.status, 200, "cers response: {}", cers.body);
    assert_eq!(cers.body["schema"], "mtagentlens.cers/v1");
    let data = &cers.body["data"];
    assert_eq!(data["certificates"].as_array().unwrap().len(), 1);
    assert_eq!(data["certificates"][0]["uniqueness"], false);
    let code = data["certificates"][0]["result"]["code"]
        .as_str()
        .expect("certificate outcome code");
    assert!(
        code.starts_with("ABSTAIN_"),
        "CERS must abstain without an authority witness: {code}"
    );
    assert_eq!(data["summary"]["certificates"], 1);
    assert_eq!(data["summary"]["unique"], 0);
    println!(
        "GET /api/runs/live/cers → {}",
        serde_json::to_string_pretty(&cers.body).unwrap()
    );
}

#[tokio::test]
async fn research_plane_api_reports_unavailable_without_fabricating_data() {
    let (_dir, log_path) = temp_paths("research-api-missing");
    // No responsibility DB at all.
    let addr = spawn_server(&log_path, None).await;

    let wam = http_get(addr, "/api/runs/live/wam", None).await;
    assert_eq!(wam.status, 200);
    assert_eq!(wam.body["data"]["research_preview"], "unavailable");
    assert_eq!(wam.body["data"]["reason"], "no_responsibility_db");
    assert_eq!(wam.body["data"]["assessments"].as_array().unwrap().len(), 0);
    assert_eq!(wam.body["data"]["live_actionable"], false);

    let cers = http_get(addr, "/api/runs/live/cers", None).await;
    assert_eq!(cers.status, 200);
    assert_eq!(cers.body["data"]["research_preview"], "unavailable");
    assert_eq!(cers.body["data"]["reason"], "no_responsibility_db");
    assert_eq!(
        cers.body["data"]["certificates"].as_array().unwrap().len(),
        0
    );
    println!(
        "missing DB → GET /api/runs/live/wam → {}",
        serde_json::to_string_pretty(&wam.body).unwrap()
    );
}

#[tokio::test]
async fn research_plane_routes_follow_the_same_bearer_auth_as_the_rest_of_the_api() {
    let (_dir, log_path) = temp_paths("research-api-auth");
    write_research_fixture(&log_path).await;
    let addr = spawn_server(&log_path, Some("secret-token")).await;

    let unauthorized = http_get(addr, "/api/runs/live/wam", None).await;
    assert_eq!(unauthorized.status, 401);
    let authorized = http_get(addr, "/api/runs/live/wam", Some("secret-token")).await;
    assert_eq!(authorized.status, 200);
    let cers = http_get(addr, "/api/runs/live/cers", None).await;
    assert_eq!(cers.status, 401);
}
