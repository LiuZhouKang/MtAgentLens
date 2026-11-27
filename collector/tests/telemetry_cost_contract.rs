// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! External contract test for list-price cost attribution in the telemetry API.
//!
//! The API may expose only an explicitly labelled *list-price estimate*
//! (`cost_kind="list_price_estimate"`): integer micro-units of the price-book
//! currency, a coverage denominator (`cost_priced_requests`), and `null` for
//! anything that was not witnessed. It is never a billed cost and never proof
//! of provider identity.

use std::path::PathBuf;

use mtagentlens::telemetry::project_events;
use serde_json::{Value, json};

const BASE_2026_06_15: u64 = 1_781_481_600_000_000_000;

fn process_exec(ts: u64, pid: u32, ppid: u32, comm: &str) -> Value {
    json!({
        "timestamp_ns": ts, "pid": pid, "comm": comm, "source": "process",
        "data": {"event": "EXEC", "pid": pid, "ppid": ppid, "comm": comm,
                 "filename": format!("/usr/bin/{comm}"), "start_time_ns": ts}
    })
}

fn ssl_ptr(pid: u32, ptr: u64) -> Value {
    json!({"pid": pid, "ssl_ptr": ptr, "connection_id": format!("conn-{pid}-{ptr}")})
}

fn http_request(ts: u64, pid: u32, ptr: u64) -> Value {
    json!({
        "timestamp_ns": ts, "pid": pid, "comm": "node", "source": "http_parser",
        "data": {"message_type": "request", "path": "/v1/messages", "tid": 7,
                 "captured_tls": ssl_ptr(pid, ptr)}
    })
}

fn llm_observation(model: &str, input_tokens: Value, output_tokens: Value) -> Value {
    json!({
        "schema": "mtagentlens.call-observation/v1",
        "protocol": "anthropic",
        "kind": "llm_response",
        "status": "completed",
        "model": model,
        "operation": "generate",
        "response_id": "resp-cost-1",
        "rpc_id": null,
        "input_tokens": input_tokens,
        "output_tokens": output_tokens,
        "cache_creation_input_tokens": 0,
        "cache_read_input_tokens": 0,
        "tool_names": [],
        "tool_calls": [],
        "arguments_digest": null,
        "finish_reasons": ["end_turn"],
        "streaming": false,
        "latency_ns": null,
        "ttft_ns": null
    })
}

fn http_response(ts: u64, pid: u32, ptr: u64, observation: Value) -> Value {
    json!({
        "timestamp_ns": ts, "pid": pid, "comm": "node", "source": "http_parser",
        "data": {"message_type": "response", "status_code": 200, "path": "/v1/messages",
                 "tid": 7, "captured_tls": ssl_ptr(pid, ptr),
                 "call_observations": [observation]}
    })
}

fn artifact_path() -> PathBuf {
    // SystemTime can resolve to the same value for two parallel tests; a
    // process-local counter guarantees a unique artifact per call.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "mtl-cost-contract-{}-{}-{}.log",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

/// Two requests on one session: one priced model, one unpriced model.
fn write_artifact() -> PathBuf {
    let pid = 7_001u32;
    let ptr = 9_901u64;
    let lines = vec![
        process_exec(1_000, pid, 1, "claude"),
        process_exec(1_001, pid + 1, pid, "node"),
        http_request(BASE_2026_06_15 - 3_000_000_000, pid, ptr),
        http_response(
            BASE_2026_06_15 - 2_000_000_000,
            pid,
            ptr,
            llm_observation("claude-opus-5-5", json!(1_000_000), json!(0)),
        ),
        http_request(BASE_2026_06_15 - 1_000_000_000, pid, ptr),
        http_response(
            BASE_2026_06_15,
            pid,
            ptr,
            llm_observation("unpriced-model-9", json!(1_000_000), json!(0)),
        ),
    ];
    let path = artifact_path();
    let mut text = String::new();
    for line in lines {
        text.push_str(&line.to_string());
        text.push('\n');
    }
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn session_and_stats_expose_labelled_list_price_with_coverage_denominator() {
    let path = write_artifact();
    let run = project_events("demo", &path);
    std::fs::remove_file(path).ok();
    assert_eq!(run.sessions.len(), 1);
    let session = &run.sessions[0];
    let session_json = serde_json::to_value(session).unwrap();

    // 1,000,000 input tokens at the 2026-06 claude-opus-5-5 list price
    // (USD 15.00 / 1M tokens) => 15_000_000 micro-USD.
    assert_eq!(session_json["cost_micros"], json!(15_000_000));
    assert_eq!(session_json["cost_currency"], json!("USD"));
    assert_eq!(session_json["cost_kind"], json!("list_price_estimate"));
    assert_eq!(session_json["cost_price_version"], json!("2026-11-15"));
    assert_eq!(session_json["requests"], json!(2));

    let stats = serde_json::to_value(run.stats.get(&session.session_id).unwrap()).unwrap();
    assert_eq!(stats["cost_micros"], json!(15_000_000));
    assert_eq!(stats["cost_currency"], json!("USD"));
    assert_eq!(stats["cost_kind"], json!("list_price_estimate"));
    assert_eq!(stats["cost_price_version"], json!("2026-11-15"));
    assert_eq!(stats["cost_priced_requests"], json!(1));
    assert_eq!(stats["requests"], json!(2));
}

#[test]
fn unpriced_requests_are_null_and_never_zero() {
    let path = write_artifact();
    let run = project_events("demo", &path);
    std::fs::remove_file(path).ok();
    let session = &run.sessions[0];
    let rows = run.trajectories.get(&session.session_id).unwrap();
    let request_rows: Vec<&mtagentlens::telemetry::TrajectoryRow> =
        rows.iter().filter(|row| row.kind == "request").collect();
    assert_eq!(request_rows.len(), 2);

    let priced = request_rows
        .iter()
        .find(|row| row.cost_micros.is_some())
        .expect("one priced row");
    assert_eq!(priced.cost_micros, Some(15_000_000));
    assert_eq!(priced.cost_kind.as_deref(), Some("list_price_estimate"));

    let unpriced = request_rows
        .iter()
        .find(|row| row.cost_micros.is_none())
        .expect("one unpriced row");
    let unpriced_json = serde_json::to_value(unpriced).unwrap();
    // The keys are present as explicit nulls so the strict frontend parser can
    // distinguish "unknown" from a missing field (never fabricated zero).
    assert_eq!(unpriced_json["cost_micros"], Value::Null);
    assert_eq!(unpriced_json["cost_currency"], Value::Null);
    assert_eq!(unpriced_json["cost_kind"], Value::Null);
    assert_eq!(unpriced_json["cost_price_version"], Value::Null);
}

#[test]
fn non_request_rows_and_unwitnessed_usage_stay_null() {
    let path = write_artifact();
    let run = project_events("demo", &path);
    // A request whose usage was not witnessed cannot be priced.
    let mut lines = Vec::new();
    let pid = 7_101u32;
    let ptr = 9_902u64;
    lines.push(process_exec(1_000, pid, 1, "claude"));
    lines.push(http_request(BASE_2026_06_15 - 1_000_000_000, pid, ptr));
    lines.push(http_response(
        BASE_2026_06_15,
        pid,
        ptr,
        llm_observation("claude-opus-5-5", Value::Null, json!(10)),
    ));
    let second = artifact_path();
    std::fs::write(
        &second,
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let unwitnessed = project_events("demo", &second);
    std::fs::remove_file(second).ok();
    let session = &unwitnessed.sessions[0];
    assert_eq!(
        session.cost_micros, None,
        "missing prompt usage must keep cost unknown, never 0"
    );
    let stats = unwitnessed
        .stats
        .get(&session.session_id)
        .expect("stats entry");
    assert_eq!(stats.cost_micros, None);
    assert_eq!(stats.cost_priced_requests, 0);

    let all_rows: Vec<&mtagentlens::telemetry::TrajectoryRow> = run
        .trajectories
        .values()
        .flat_map(|rows| rows.iter())
        .collect();
    for row in all_rows.iter().filter(|row| row.kind != "request") {
        assert_eq!(row.cost_micros, None, "{} rows carry no cost", row.kind);
    }
}
