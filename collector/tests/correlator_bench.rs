// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! ADR-0027 M2b hotspot #2 benchmark: `EvidenceCorrelator` streaming path.
//!
//! Drives the real `EvidenceCorrelator` directly with a request-heavy mix of
//! tool intents and file actions so the per-event `on_intent`/`on_action`
//! cross-match cost is measured without the rest of the runtime.
//!
//! Env gated (a real test, not an ignored debt marker): exits immediately when
//! `MTL_CORRELATOR_BENCH_EVENTS` is unset. Prints one `CORRELATOR_BENCH_RESULT`
//! JSON line with wall, throughput, per-event p50/p95/p99/max, RSS, buffer
//! occupancy and correlation counts.
//!
//! Usage (before/after evidence):
//!   MTL_CORRELATOR_BENCH_EVENTS=4000 \
//!     cargo test --release --test correlator_bench correlator_bench -- --nocapture
//!
//! `MTL_CORRELATOR_BENCH_BUFFER_MAX` overrides the correlator buffer cap
//! (default: production 10_000) to expose the O(buffer) scan at smaller sizes.

use mtagentlens::responsibility::evidence::EvidenceCorrelator;
use mtagentlens::responsibility::signals::SignalGraph;
use mtagentlens::responsibility::signals::signal_snapshot::ProcessExecInfo;
use mtagentlens::responsibility::types::{
    Action, ActionCandidateType, ActionId, ActionOutcome, CandidateDerivationMode, Intent,
    IntentAuthoritySource, IntentClass, IntentId, IntentParseState, MessageId, NormalizedArg,
    ProcessId, SignalClass,
};
use std::time::Instant;

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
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

fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[rank.min(sorted.len() - 1)]
}

fn summary_ns(mut samples: Vec<u64>) -> serde_json::Value {
    if samples.is_empty() {
        return serde_json::json!({"count": 0});
    }
    samples.sort_unstable();
    let total: u64 = samples.iter().sum();
    serde_json::json!({
        "count": samples.len(),
        "total_ns": total,
        "p50_ns": percentile(&samples, 0.50),
        "p95_ns": percentile(&samples, 0.95),
        "p99_ns": percentile(&samples, 0.99),
        "max_ns": *samples.last().unwrap(),
    })
}

const SESSIONS: u64 = 8;

fn session_pid(session: u64) -> ProcessId {
    ProcessId::new(5_000 + session as u32 * 10, 1_700_000_000_000_000_000)
}

fn build_snapshot() -> std::sync::Arc<mtagentlens::responsibility::signals::SignalSnapshot> {
    let mut graph = SignalGraph::new();
    graph.observe_exec(
        ProcessId::new(1, 0),
        ProcessId::new(0, 0),
        ProcessExecInfo {
            comm: "init".into(),
            ..Default::default()
        },
        None,
        0,
    );
    for session in 0..SESSIONS {
        let pid = session_pid(session);
        graph.observe_exec(
            pid,
            ProcessId::new(1, 0),
            ProcessExecInfo {
                comm: "claude".into(),
                ..Default::default()
            },
            None,
            pid.start_time_ns,
        );
    }
    graph.snapshot()
}

/// Deterministic splitmix64 so every path is unique with no long shared
/// substring beyond `/data/` (< 8 chars). A common prefix like
/// `/workspace/bench/session-` would make every path pair match at L5 and turn
/// the benchmark into an artificial all-pairs explosion.
fn mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = value;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn fixture_path(session: u64, index: u64) -> String {
    // Unique per slot: each intent has at most one matching action, so the
    // benchmark measures scan cost rather than an artificial all-pairs
    // explosion of the linked-evidence map.
    // Unique first component + 32 hex chars: realistic per-session
    // workspaces, no shared component prefix or 8-gram between paths.
    let _ = session;
    format!(
        "/w{:016x}/{:016x}{:016x}.bin",
        mix(index ^ 0x1357_9BDF_2468_ACE0),
        mix(index ^ 0xABCD_EF01_2345_6789),
        mix(index.wrapping_mul(0xD1B5_4A32_D192_ED03))
    )
}

fn make_intent(index: u64, session: u64, ts: u64) -> Intent {
    // Every third turn asks to read a path that a following action touches;
    // the rest read a path that will never be observed, so both the match and
    // the no-match path are measured.
    // Every 5th intent reads a path that is never observed (diagnostic path).
    let matching = index % 10 != 8;
    let slot = if matching { index } else { index + 100_000 };
    let tool = if index % 3 == 0 { "Read" } else { "Write" };
    let args = vec![NormalizedArg::Path(fixture_path(session, slot))];
    Intent {
        intent_id: IntentId::new(),
        process_id: session_pid(session),
        message_id: MessageId::new(),
        tool_name: tool.to_string(),
        tool_args: args,
        intent_class: IntentClass::SideEffect,
        parse_state: IntentParseState::Complete,
        primary_matching_eligible: true,
        authority_source: IntentAuthoritySource::SseResponseToolUse,
        timestamp_ns: ts,
        native_tool_call: None,
        declared_conversation_id: None,
    }
}

fn make_action(index: u64, session: u64, ts: u64) -> Action {
    // Action index i (odd) matches the intent at index i-1 (even) exactly.
    let slot = index.saturating_sub(1);
    Action {
        outcome: ActionOutcome::Succeeded,
        syscall_ret: Some(0),
        syscall_name: None,
        action_id: ActionId::new(),
        process_id: session_pid(session),
        action_type: ActionCandidateType::FileRead,
        fd: None,
        normalized_args: vec![NormalizedArg::Path(fixture_path(session, slot))],
        derivation_mode: CandidateDerivationMode::Direct,
        signal_class: SignalClass::HighSignal,
        timestamp_ns: ts,
    }
}

#[test]
fn correlator_bench() {
    let Ok(events_raw) = std::env::var("MTL_CORRELATOR_BENCH_EVENTS") else {
        eprintln!("CORRELATOR_BENCH_SKIP: set MTL_CORRELATOR_BENCH_EVENTS to run");
        return;
    };
    let events: u64 = events_raw
        .trim()
        .parse()
        .expect("events must be an integer");
    assert!(events > 0, "MTL_CORRELATOR_BENCH_EVENTS must be positive");
    let buffer_max = env_u64("MTL_CORRELATOR_BENCH_BUFFER_MAX", 10_000) as usize;
    let ttl_ns = env_u64("MTL_CORRELATOR_BENCH_TTL_NS", 120_000_000_000);

    let snapshot = build_snapshot();
    let mut correlator = EvidenceCorrelator::with_buffer_config(buffer_max, ttl_ns);
    let mut intent_ns = Vec::with_capacity(events as usize / 2 + 1);
    let mut action_ns = Vec::with_capacity(events as usize / 2 + 1);
    let mut evidence_total = 0u64;

    let rss_before_kb = proc_status_kilobytes("VmRSS:").unwrap_or(0);
    let started = Instant::now();
    for index in 0..events {
        let ts = 1_700_000_000_000_000_000 + index * 2_000_000;
        let session = (index / 4_000) % SESSIONS;
        if index % 2 == 0 {
            let intent = make_intent(index, session, ts);
            let call = Instant::now();
            evidence_total += correlator.on_intent(intent, &snapshot).len() as u64;
            intent_ns.push(call.elapsed().as_nanos() as u64);
        } else {
            let action = make_action(index, session, ts);
            let call = Instant::now();
            evidence_total += correlator.on_action(action, &snapshot).len() as u64;
            action_ns.push(call.elapsed().as_nanos() as u64);
        }
    }
    let elapsed = started.elapsed();
    let peak_rss_kb = proc_status_kilobytes("VmHWM:").unwrap_or(rss_before_kb);
    let diagnostics = correlator.drain_diagnostics().len();
    let intent_buffer = correlator.intent_buffer_len();
    let action_buffer = correlator.action_buffer_len();
    let correlation_count = correlator.correlation_count();
    drop(correlator);

    let intent_summary = summary_ns(intent_ns);
    let action_summary = summary_ns(action_ns);
    let all_count = intent_summary["count"].as_u64().unwrap_or(0)
        + action_summary["count"].as_u64().unwrap_or(0);
    let all_total_ns = intent_summary["total_ns"].as_u64().unwrap_or(0)
        + action_summary["total_ns"].as_u64().unwrap_or(0);
    let correlator_events_per_sec = if all_total_ns > 0 {
        all_count as f64 * 1_000_000_000.0 / all_total_ns as f64
    } else {
        0.0
    };
    let evidence_by_level = serde_json::json!({
        "linked_pairs": correlation_count,
        "evidence_returned": evidence_total,
    });
    let result = serde_json::json!({
        "schema": "mtagentlens.correlator-bench/v1",
        "workload": "request-heavy",
        "events": events,
        "buffer_max": buffer_max,
        "ttl_ns": ttl_ns,
        "wall_ms": elapsed.as_secs_f64() * 1_000.0,
        "end_to_end_events_per_sec": events as f64 / elapsed.as_secs_f64().max(1e-9),
        "correlator_events_per_sec": correlator_events_per_sec,
        "on_intent": intent_summary,
        "on_action": action_summary,
        "intent_buffer": intent_buffer,
        "action_buffer": action_buffer,
        "correlation_count": correlation_count,
        "evidence": evidence_by_level,
        "diagnostics": diagnostics,
        "rss_before_mb": rss_before_kb as f64 / 1024.0,
        "peak_rss_mb": peak_rss_kb as f64 / 1024.0,
    });
    println!("CORRELATOR_BENCH_RESULT {result}");
}
