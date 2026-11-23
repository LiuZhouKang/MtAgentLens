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

/// Sample RSS on a timer while the benchmark runs.
///
/// Start/end points alone cannot say *when* memory grows, which is exactly what
/// is needed to tell "steady accumulation" apart from "one large allocation".
/// The samples are returned as (elapsed_ms, rss_kb) pairs.
struct RssSampler {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<Vec<(u64, u64, u64, u64)>>>,
}

impl RssSampler {
    fn start(interval: std::time::Duration) -> Self {
        use std::sync::atomic::Ordering;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_for_thread = std::sync::Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            let started = Instant::now();
            let mut samples: Vec<(u64, u64, u64, u64)> = Vec::new();
            while !stop_for_thread.load(Ordering::Relaxed) {
                if let Some((total, anon, dirty)) = rss_split_kilobytes() {
                    samples.push((started.elapsed().as_millis() as u64, total, anon, dirty));
                }
                std::thread::sleep(interval);
            }
            samples
        });
        Self {
            stop,
            handle: Some(handle),
        }
    }

    fn finish(mut self) -> Vec<(u64, u64, u64, u64)> {
        use std::sync::atomic::Ordering;
        self.stop.store(true, Ordering::Relaxed);
        self.handle
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default()
    }
}

/// Read a `key: <n> kB` value from `/proc/self/smaps_rollup`.
///
/// `VmRSS` says how much memory is resident, not what it is. `Anonymous` is the
/// heap/stack side (allocator growth), while `Private_Dirty` file-backed pages
/// belong to SQLite and its WAL. Without that split, "RSS grew by 280 B/event"
/// cannot be attributed to either the runtime or the database.
fn smaps_rollup_kilobytes(field: &str) -> Option<u64> {
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
    for line in rollup.lines() {
        if let Some(rest) = line.strip_prefix(field) {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

/// Resident-memory split at one instant: (total, anonymous, private_dirty).
fn rss_split_kilobytes() -> Option<(u64, u64, u64)> {
    Some((
        smaps_rollup_kilobytes("Rss:")?,
        smaps_rollup_kilobytes("Anonymous:")?,
        smaps_rollup_kilobytes("Private_Dirty:")?,
    ))
}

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
    // `MTL_BENCH_FIXED_CONN=1` reuses one TLS connection for every event, which
    // separates "cost per distinct connection" from "cost per event".
    let ssl_ptr = if env_u64("MTL_BENCH_FIXED_CONN", 0) != 0 {
        900_000
    } else {
        900_000 + (index / 5)
    };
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

// `worker_threads` used to be a hardcoded attribute value of 2, which caps
// single-instance throughput at two cores no matter how many are available.
// An explicit runtime keeps the default at 2 (so earlier numbers stay
// comparable) while letting MTL_BENCH_WORKER_THREADS measure the real ceiling.
#[test]
fn responsibility_m0_bench() {
    let workers = env_u64("MTL_BENCH_WORKER_THREADS", 2).clamp(1, 64) as usize;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .expect("bench runtime");
    runtime.block_on(bench_body(workers));
}

async fn bench_body(workers: usize) {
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

    // `MTL_BENCH_GENERATOR_ONLY=1` measures the synthetic-event generator alone.
    //
    // Pair it with `perf stat -e instructions` rather than with wall-clock:
    // the development laptop runs `platform_profile=low-power` /
    // `governor=powersave`, so cores sit at 15-39% of their maximum frequency and
    // a time-based subtraction is invalid (the two runs execute at different
    // clock speeds). Instruction counts are frequency-independent: measured
    // 4.91e9 instructions for the generator vs 35.64e9 for the full bench at
    // 300k mixed events, i.e. product code is ~86% of the work and the harness
    // ~14%.
    //
    // Without this, a perf profile of the bench cannot be split into "product
    // cost" and "harness cost": the generator builds a large `json!` payload per
    // event, and an earlier investigation attributed 14.6% of the run to
    // `_int_malloc` reached through `http_response` — the generator, not the
    // collector. Measuring the generator by itself gives the subtraction
    // baseline, so the next profile can say how much of the total is product.
    if std::env::var_os("MTL_BENCH_GENERATOR_ONLY").is_some() {
        let started = std::time::Instant::now();
        let mut sink = 0u64;
        for index in 0..events {
            let event = synthetic_event(index, &workload);
            // Consume the event so the compiler cannot elide construction.
            sink = sink
                .wrapping_add(event.timestamp)
                .wrapping_add(event.data.as_object().map_or(0, |o| o.len() as u64));
        }
        let elapsed = started.elapsed();
        let per_sec = events as f64 / elapsed.as_secs_f64();
        eprintln!(
            "GENERATOR_RESULT {{\"workload\":\"{workload}\",\"events\":{events},\
             \"elapsed_ms\":{:.3},\"events_per_sec\":{per_sec:.1},\"sink\":{sink}}}",
            elapsed.as_secs_f64() * 1000.0
        );
        return;
    }

    // `MTL_BENCH_KEEP_DB=<path>` keeps the database so per-table sizes can be
    // inspected after the run. Retention design needs to know which tables hold
    // the bytes; a tempdir that deletes itself cannot answer that.
    let keep_dir = std::env::var("MTL_BENCH_KEEP_DB").ok();
    let dir = match keep_dir {
        Some(path) => {
            std::fs::create_dir_all(&path).expect("create keep-db dir");
            tempfile::TempDir::new_in(path).expect("keep-db tempdir")
        }
        None => tempfile::tempdir().expect("tempdir"),
    };
    let db_path = dir.path().join("responsibility-bench.db");
    let writer = PersistenceWriter::new(WriterConfig {
        db_path: db_path.to_string_lossy().to_string(),
        // Mirror the production default (ADR-0031); the env override exists so
        // a capacity A/B can be run without rebuilding.
        channel_capacity: env_u64(
            "MTL_BENCH_CHANNEL_CAPACITY",
            WriterConfig::default().channel_capacity as u64,
        ) as usize,
        batch_size: 1_000,
        batch_interval_ms: 50,
    })
    .expect("persistence writer");
    let (alert_tx, _alert_rx) = tokio::sync::broadcast::channel(64);
    let disable_patterns = env_u64("MTL_BENCH_DISABLE_PATTERNS", 0) != 0;
    let disable_delegation = env_u64("MTL_BENCH_DISABLE_DELEGATION", 0) != 0;
    let config = RuntimeConfig {
        debounce_ms,
        trigger_every_n: trigger_every as usize,
        max_observer_calls: 0,
        disable_observer: true,
        disable_patterns,
        disable_delegation,
        scenario_id: Some("m0-bench".to_string()),
        run_mode: Some(mode.clone()),
        authority: None,
        ..RuntimeConfig::default()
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
    let sampler = RssSampler::start(std::time::Duration::from_millis(100));
    let loop_started = Instant::now();
    runtime
        .process(stream)
        .await
        .expect("process synthetic stream");
    let loop_elapsed = loop_started.elapsed();
    producer.await.expect("producer task");
    let rss_samples = sampler.finish();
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

    // RSS budget assertion.
    //
    // The 300MB target lived only in documentation, so the four unbounded-growth
    // defects fixed in this session could be reintroduced by any change without
    // a gate noticing. `MTL_BENCH_RSS_BUDGET_MB` turns the target into an
    // assertion; the default run leaves it unset so exploratory measurements
    // (which deliberately exceed the budget to find the slope) still work.
    if let Ok(raw) = std::env::var("MTL_BENCH_RSS_BUDGET_MB") {
        let budget_mb: f64 = raw
            .trim()
            .parse()
            .expect("MTL_BENCH_RSS_BUDGET_MB must be a number");
        let peak_mb = peak_rss_kb as f64 / 1024.0;
        assert!(
            peak_mb <= budget_mb,
            "peak RSS {peak_mb:.1}MB exceeds the {budget_mb:.0}MB budget at \
             {events} events ({workload}); a bounded buffer was probably lost"
        );
    }
    // SQLite's resident footprint is not the main file: in WAL mode the `-wal`
    // and `-shm` sidecars hold pages that are mapped and dirty. Reporting only
    // the main file understates the database's memory by whatever the WAL has
    // accumulated, which is exactly the quantity an RSS investigation needs.
    let sidecar_bytes = |suffix: &str| {
        let mut path = db_path.clone().into_os_string();
        path.push(suffix);
        std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
    };
    let db_main_bytes = std::fs::metadata(&db_path)
        .map(|meta| meta.len())
        .unwrap_or(0);
    let db_wal_bytes = sidecar_bytes("-wal");
    let db_shm_bytes = sidecar_bytes("-shm");
    let db_bytes = db_main_bytes + db_wal_bytes + db_shm_bytes;
    // DB growth budget.
    //
    // The database has no retention policy: measured 72.6MB per 1M events, so a
    // 24h deployment at 21k ev/s would write ~132GB. That is a product decision
    // (needs an ADR), but the *rate* must at least be observable and guarded, or
    // a change that doubles row size per event would go unnoticed until disks
    // fill in production.
    if let Ok(raw) = std::env::var("MTL_BENCH_DB_BYTES_PER_EVENT") {
        let budget: f64 = raw
            .trim()
            .parse()
            .expect("MTL_BENCH_DB_BYTES_PER_EVENT must be a number");
        let per_event = db_bytes as f64 / events as f64;
        assert!(
            per_event <= budget,
            "database wrote {per_event:.1} B/event, exceeding the {budget:.1} B/event \
             budget ({events} events, {db_bytes} bytes total); per-event row size grew"
        );
    }

    // Build the trace outside the big `json!` literal: nesting it inline trips
    // the macro recursion limit.
    let rss_growth = {
        let to_mb = |kb: u64| (kb as f64 / 1024.0 * 10.0).round() / 10.0;
        let peak = rss_samples.iter().max_by_key(|(_, total, _, _)| *total);
        // Anonymous vs file-backed is the difference between "the runtime keeps
        // data" and "SQLite keeps pages"; the totals alone cannot tell them apart.
        json!({
            "samples": rss_samples.len(),
            "first_mb": rss_samples.first().map(|(_, total, _, _)| to_mb(*total)),
            "last_mb": rss_samples.last().map(|(_, total, _, _)| to_mb(*total)),
            "max_mb": peak.map(|(_, total, _, _)| to_mb(*total)),
            "max_at_ms": peak.map(|(ms, _, _, _)| *ms),
            "anonymous_first_mb": rss_samples.first().map(|(_, _, anon, _)| to_mb(*anon)),
            "anonymous_last_mb": rss_samples.last().map(|(_, _, anon, _)| to_mb(*anon)),
            "anonymous_max_mb": rss_samples.iter().map(|(_, _, anon, _)| *anon).max().map(to_mb),
            "private_dirty_first_mb": rss_samples.first().map(|(_, _, _, dirty)| to_mb(*dirty)),
            "private_dirty_last_mb": rss_samples.last().map(|(_, _, _, dirty)| to_mb(*dirty)),
            "private_dirty_max_mb": rss_samples.iter().map(|(_, _, _, dirty)| *dirty).max().map(to_mb),
            "trace": rss_samples
                .iter()
                .map(|(ms, total, anon, dirty)| json!([ms, to_mb(*total), to_mb(*anon), to_mb(*dirty)]))
                .collect::<Vec<_>>(),
        })
    };

    let db_files = json!({
        "main": db_main_bytes,
        "wal": db_wal_bytes,
        "shm": db_shm_bytes,
        "total": db_bytes,
    });

    // Built by insertion rather than one `json!` literal: with the memory split
    // and DB file breakdown added, the nested literal trips the macro recursion
    // limit. Insertion has no such limit and is equally explicit.
    let mut result = serde_json::Map::new();
    let mut put = |key: &str, value: serde_json::Value| {
        result.insert(key.to_string(), value);
    };
    put("schema", json!("mtagentlens.responsibility-bench/v1"));

    put("schema", json!("mtagentlens.responsibility-bench/v1"));
    put("mode", json!(mode));
    put("worker_threads", json!(workers));
    put("workload", json!(workload));
    put("events", json!(events));
    put("state", json!(metrics["state"]));
    // Produced vs routed: the payload normalizer can emit extra synthesized
    // events when it releases a connection, so the two counts differ and the
    // difference is a candidate explanation for per-connection cost.
    put("events_routed", json!(metrics["events_routed"]));
    put("signal_maps", json!(metrics["state"]["signal_maps"]));
    put(
        "live_process_evictions",
        json!(metrics["state"]["live_process_evictions"]),
    );
    // Dedupe sets are the suspected unbounded holder; surface them at top level
    // so a memory investigation does not have to dig through `state`.
    put(
        "dedupe_sets",
        json!({
            "persisted_intent_ids": metrics["state"]["persisted_intent_ids"],
            "persisted_action_ids": metrics["state"]["persisted_action_ids"],
            "persisted_identity_mappings": metrics["state"]["persisted_identity_mappings"],
            "wam_persisted_certificates": metrics["state"]["wam_persisted_certificates"],
            "wam_persisted_attribution": metrics["state"]["wam_persisted_attribution"],
        }),
    );
    put("trigger_every", json!(trigger_every));
    put("debounce_ms", json!(debounce_ms));
    put("disable_patterns", json!(disable_patterns));
    put("disable_delegation", json!(disable_delegation));
    put("wall_ms", json!(loop_elapsed.as_secs_f64() * 1_000.0));
    put("route_events_per_sec", json!(route_events_per_sec));
    put("end_to_end_events_per_sec", json!(end_to_end_per_sec));
    put("triggers", json!(trigger["total_count"]));
    put("trigger_requests", json!(policy["requests"]));
    put("triggers_coalesced", json!(policy["coalesced"]));
    put("trigger_policy", json!(policy["policy"]));
    put("route_p50_us", json!(route["p50_us"]));
    put("route_p95_us", json!(route["p95_us"]));
    put("route_p99_us", json!(route["p99_us"]));
    put("route_max_us", json!(route["max_us"]));
    put(
        "snapshot_p50_us",
        json!(metrics["latency"]["snapshot"]["p50_us"]),
    );
    put(
        "snapshot_p95_us",
        json!(metrics["latency"]["snapshot"]["p95_us"]),
    );
    put(
        "snapshot_max_us",
        json!(metrics["latency"]["snapshot"]["max_us"]),
    );
    put(
        "snapshot_count",
        json!(metrics["latency"]["snapshot"]["total_count"]),
    );
    put("correlator", json!(metrics["correlator"]));
    put("trigger_p50_us", json!(trigger["p50_us"]));
    put("trigger_p95_us", json!(trigger["p95_us"]));
    put("trigger_p99_us", json!(trigger["p99_us"]));
    put("trigger_max_us", json!(trigger["max_us"]));
    // The source metric is `p50_us`, so this value is microseconds. The field
    // used to be named `finalize_ms`, which made every reader (and one
    // investigation) divide by nothing and conclude finalize took minutes
    // instead of milliseconds.
    put(
        "finalize_us",
        json!(metrics["latency"]["finalize"]["p50_us"]),
    );
    put("buffer_sizes", json!(metrics["buffer_sizes_at_trigger"]));
    put("buffer", json!(metrics["buffer"]));
    put("scope_reduced", json!(metrics["scope_reduced"]));
    put(
        "evictions_total",
        json!(metrics["buffer"]["evictions"]["total"]),
    );
    put("persistence", json!(metrics["persistence"]));
    put("rss_before_mb", json!(rss_before_kb as f64 / 1024.0));
    put(
        "rss_after_route_mb",
        json!(rss_after_route_kb as f64 / 1024.0),
    );
    put("peak_rss_mb", json!(peak_rss_kb as f64 / 1024.0));
    // Growth over time, so "accumulates steadily" can be told apart from
    // "one large allocation". Only emitted when there is something to say.
    put("rss_growth_mb", json!(rss_growth));
    put("db_bytes", json!(db_bytes));
    put("db_files", json!(db_files));

    println!(
        "BENCH_RESULT {result}",
        result = serde_json::Value::Object(result)
    );
    drop(runtime);
    // `MTL_BENCH_KEEP_DB` keeps the database for per-table size inspection.
    // Retention design needs to know which tables hold the bytes.
    if std::env::var_os("MTL_BENCH_KEEP_DB").is_some() {
        // `into_path` disarms the TempDir guard; otherwise dropping `dir` at the
        // end of this function deletes the files we just said to keep.
        let kept = dir.keep();
        eprintln!(
            "BENCH_DB_PATH={}",
            kept.join("responsibility-bench.db").display()
        );
    } else {
        let _ = std::fs::remove_dir_all(dir.path());
    }
}
