// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! ADR-0027 M0 stress harness for the responsibility runtime hot path.
//!
//! Runs a synthetic event stream of configurable size through
//! `route_event` → `trigger` → `finalize` and prints one `BENCH_RESULT` JSON
//! line (throughput, trigger quantiles, finalize duration, buffer occupancy,
//! evictions, RSS). Driven by `scripts/bench-responsibility.sh`; it exits
//! immediately when `MTL_BENCH_EVENTS` is unset so the normal test suite stays
//! fast (this is a real env-gated test, not an ignored debt marker).
//!
//! Environment:
//!   MTL_BENCH_EVENTS         number of synthetic events (e.g. 10000/100000/1000000)
//!   MTL_BENCH_TRIGGER_EVERY  count-trigger threshold in events (default 50)
//!   MTL_BENCH_DEBOUNCE_MS    debounce/min-trigger interval; 0 = no time tick
//!   MTL_BENCH_WORKLOAD       mixed (default) | process | request
//!   MTL_BENCH_MODE           label only (default/live-like/ingest-only/fixed-trigger/bounded/force-trigger)
//!   MTL_RUNTIME_MAX_BUFFER_* optional explicit caps (bounded stress mode)
//!   MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS  override coalescing interval (0 = pre-M0 force-trigger)
//!
//! The stream is driven through `ResponsibilityRuntime::process`, i.e. the
//! real live analyzer path, so the measured trigger cadence includes the M0
//! coalescing policy.

use mtagentlens::framework::analyzers::Analyzer;
use mtagentlens::framework::core::Event;
use mtagentlens::framework::runners::EventStream;
use mtagentlens::responsibility::observer::mock::MockObserverProvider;
use mtagentlens::responsibility::persistence::{PersistenceWriter, WriterConfig};
use mtagentlens::responsibility::runtime::{ResponsibilityRuntime, RuntimeConfig};
use serde_json::json;
use std::time::Instant;
use tokio_stream::wrappers::ReceiverStream;

fn proc_status_kilobytes(field: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix(field) {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn process_exec(ts: u64, pid: u32) -> Event {
    Event::new_with_timestamp(
        ts,
        "process".into(),
        pid,
        "claude".into(),
        json!({
            "event": "EXEC",
            "pid": pid,
            "ppid": 1,
            "comm": "claude",
            "filename": "/usr/local/bin/claude",
            "start_time_ns": ts,
        }),
    )
}

fn http_request(ts: u64, pid: u32, ssl_ptr: u64) -> Event {
    Event::new_with_timestamp(
        ts,
        "http_parser".into(),
        pid,
        "HTTP Client".into(),
        json!({
            "tid": 900,
            "message_type": "request",
            "first_line": "POST /v1/messages HTTP/1.1",
            "method": "POST",
            "path": "/v1/messages",
            "protocol": "HTTP/1.1",
            "status_code": null,
            "headers": {"content-type": "application/json"},
            "body": "{}",
            "total_size": 512,
            "has_body": true,
            "is_chunked": false,
            "content_length": 2,
            "original_source": "ssl",
            "captured_tls": {"pid": pid, "ssl_ptr": ssl_ptr},
        }),
    )
}

fn http_response(ts: u64, pid: u32, ssl_ptr: u64, turn: u64) -> Event {
    Event::new_with_timestamp(
        ts,
        "http_parser".into(),
        pid,
        "HTTP Client".into(),
        json!({
            "tid": 900,
            "message_type": "response",
            "first_line": "HTTP/1.1 200 OK",
            "protocol": "HTTP/1.1",
            "status_code": 200,
            "status_text": "OK",
            "headers": {"content-type": "application/json"},
            "body": "{}",
            "total_size": 4096,
            "has_body": true,
            "is_chunked": true,
            "original_source": "ssl",
            "call_observations": [{
                "schema": "mtagentlens.call-observation/v1",
                "protocol": "anthropic",
                "kind": "llm_response",
                "status": "completed",
                "model": "claude-opus-5-5",
                "operation": "generate",
                "response_id": format!("msg-bench-{turn}"),
                "input_tokens": 900,
                "output_tokens": 120,
                "tool_names": ["Bash"],
                "tool_calls": [{"id": format!("toolu-bench-{turn}"), "name": "Bash", "index": 0,
                                "arguments_digest": format!("{turn:064x}")}],
                "finish_reasons": ["tool_use"],
                "streaming": true,
                "latency_ns": 900_000_000,
                "ttft_ns": 120_000_000,
            }],
            "captured_tls": {"pid": pid, "ssl_ptr": ssl_ptr},
        }),
    )
}

fn file_access(ts: u64, pid: u32, slot: u64) -> Event {
    Event::new_with_timestamp(
        ts,
        "file_access".into(),
        pid,
        "claude".into(),
        json!({
            "event": "FILE_OPEN",
            "filepath": format!("/workspace/bench/fixture-{}.txt", slot % 97),
            "access_type": "Read",
            "workspace_boundary": "inside",
            "risk_level": "low",
        }),
    )
}

fn network_connect(ts: u64, pid: u32) -> Event {
    Event::new_with_timestamp(
        ts,
        "process".into(),
        pid,
        "node".into(),
        json!({
            "event": "NETWORK_CONNECT",
            "net_op": {"host": "api.anthropic.com", "port": 443},
            "outcome": "ok",
        }),
    )
}

fn synthetic_event(index: u64, workload: &str) -> Event {
    let ts = 1_700_000_000_000_000_000 + index * 2_000_000;
    let session = (index / 4_000) % 8;
    let pid = 5_000 + (session as u32) * 10;
    let turn = index / 5 + 1;
    let ssl_ptr = 900_000 + (index / 5);
    match workload {
        // Process/signal-only: no captured request bodies, so the O(graph)
        // signal snapshot is never cloned on the route path.
        "process" => {
            if index % 100 == 0 {
                process_exec(ts, pid)
            } else if index % 2 == 0 {
                network_connect(ts, pid)
            } else {
                file_access(ts, pid, index)
            }
        }
        // Request-heavy: every event carries a captured LLM request body, which
        // drives one full signal-graph snapshot per event.
        "request" => {
            if index % 2 == 0 {
                http_request(ts, pid, ssl_ptr)
            } else {
                http_response(ts, pid, ssl_ptr, turn)
            }
        }
        _ => {
            if index % 4_000 == 0 {
                return process_exec(ts, pid);
            }
            match index % 5 {
                0 => http_request(ts, pid, ssl_ptr),
                1 => http_response(ts, pid, ssl_ptr, turn),
                2 => file_access(ts, pid, index),
                3 => network_connect(ts, pid),
                _ => http_request(ts, pid, ssl_ptr + 1),
            }
        }
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn responsibility_m0_bench() {
    let Ok(events_raw) = std::env::var("MTL_BENCH_EVENTS") else {
        eprintln!("BENCH_SKIP: set MTL_BENCH_EVENTS to run the M0 stress harness");
        return;
    };
    let events: u64 = events_raw
        .trim()
        .parse()
        .expect("MTL_BENCH_EVENTS must be an integer");
    assert!(events > 0, "MTL_BENCH_EVENTS must be positive");
    let trigger_every = env_u64("MTL_BENCH_TRIGGER_EVERY", 50).max(1);
    let debounce_ms = env_u64("MTL_BENCH_DEBOUNCE_MS", 2_000);
    let mode = std::env::var("MTL_BENCH_MODE").unwrap_or_else(|_| "default".to_string());
    let workload = std::env::var("MTL_BENCH_WORKLOAD").unwrap_or_else(|_| "mixed".to_string());

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("responsibility-bench.db");
    let writer = PersistenceWriter::new(WriterConfig {
        db_path: db_path.to_string_lossy().to_string(),
        channel_capacity: 8_192,
        batch_size: 1_000,
        batch_interval_ms: 50,
    })
    .expect("persistence writer");
    let (alert_tx, _alert_rx) = tokio::sync::broadcast::channel(64);
    let config = RuntimeConfig {
        debounce_ms,
        trigger_every_n: trigger_every as usize,
        max_observer_calls: 0,
        disable_observer: true,
        disable_patterns: false,
        disable_delegation: false,
        scenario_id: Some("m0-bench".to_string()),
        run_mode: Some(mode.clone()),
        authority: None,
    };
    let mut runtime = ResponsibilityRuntime::new(
        config,
        writer,
        alert_tx,
        Box::new(MockObserverProvider::with_responses(Vec::new())),
    );

    // Production shape: a producer feeds the analyzer chain's EventStream; the
    // runtime's own `process()` loop decides when to trigger (M0 coalescing).
    let (tx, rx) = tokio::sync::mpsc::channel::<Event>(2_048);
    let producer_events = events;
    let producer_workload = workload.clone();
    let producer = tokio::spawn(async move {
        for index in 0..producer_events {
            if tx
                .send(synthetic_event(index, &producer_workload))
                .await
                .is_err()
            {
                break;
            }
        }
        drop(tx);
    });
    let stream: EventStream = Box::pin(ReceiverStream::new(rx));

    let rss_before_kb = proc_status_kilobytes("VmRSS:").unwrap_or(0);
    let loop_started = Instant::now();
    runtime
        .process(stream)
        .await
        .expect("process synthetic stream");
    let loop_elapsed = loop_started.elapsed();
    producer.await.expect("producer task");
    let rss_after_route_kb = proc_status_kilobytes("VmRSS:").unwrap_or(0);
    let metrics = runtime.m0_metrics();
    let route = &metrics["latency"]["route_event"];
    let route_count = route["total_count"].as_u64().unwrap_or(0);
    let route_total_ns = route["total_ns"].as_u64().unwrap_or(0);
    let route_events_per_sec = if route_total_ns > 0 {
        route_count as f64 * 1_000_000_000.0 / route_total_ns as f64
    } else {
        0.0
    };
    let end_to_end_per_sec = events as f64 / loop_elapsed.as_secs_f64().max(1e-9);
    let trigger = &metrics["latency"]["trigger"];
    let policy = &metrics["trigger_policy"];
    let peak_rss_kb = proc_status_kilobytes("VmHWM:").unwrap_or(rss_after_route_kb);
    let db_bytes = std::fs::metadata(&db_path)
        .map(|meta| meta.len())
        .unwrap_or(0);

    let result = json!({
        "schema": "mtagentlens.responsibility-bench/v1",
        "mode": mode,
        "workload": workload,
        "events": events,
        "state": metrics["state"],
        "trigger_every": trigger_every,
        "debounce_ms": debounce_ms,
        "wall_ms": loop_elapsed.as_secs_f64() * 1_000.0,
        "route_events_per_sec": route_events_per_sec,
        "end_to_end_events_per_sec": end_to_end_per_sec,
        "triggers": trigger["total_count"],
        "trigger_requests": policy["requests"],
        "triggers_coalesced": policy["coalesced"],
        "trigger_policy": policy["policy"],
        "route_p50_us": route["p50_us"],
        "route_p95_us": route["p95_us"],
        "route_p99_us": route["p99_us"],
        "route_max_us": route["max_us"],
        "snapshot_p50_us": metrics["latency"]["snapshot"]["p50_us"],
        "snapshot_p95_us": metrics["latency"]["snapshot"]["p95_us"],
        "snapshot_max_us": metrics["latency"]["snapshot"]["max_us"],
        "snapshot_count": metrics["latency"]["snapshot"]["total_count"],
        "correlator": metrics["correlator"],
        "trigger_p50_us": trigger["p50_us"],
        "trigger_p95_us": trigger["p95_us"],
        "trigger_p99_us": trigger["p99_us"],
        "trigger_max_us": trigger["max_us"],
        "finalize_ms": metrics["latency"]["finalize"]["p50_us"],
        "buffer_sizes": metrics["buffer_sizes_at_trigger"],
        "buffer": metrics["buffer"],
        "scope_reduced": metrics["scope_reduced"],
        "evictions_total": metrics["buffer"]["evictions"]["total"],
        "persistence": metrics["persistence"],
        "rss_before_mb": rss_before_kb as f64 / 1024.0,
        "rss_after_route_mb": rss_after_route_kb as f64 / 1024.0,
        "peak_rss_mb": peak_rss_kb as f64 / 1024.0,
        "db_bytes": db_bytes,
    });
    println!("BENCH_RESULT {result}");
    drop(runtime);
    let _ = std::fs::remove_dir_all(dir.path());
}
