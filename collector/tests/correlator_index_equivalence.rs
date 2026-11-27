// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! M2b frozen-fixture equivalence: the inverted-index correlator returns the
//! same evidence levels/linked pairs as the pre-M2b full-scan behavior on a
//! deterministic request-heavy sequence, and its bounded index survives ring
//! eviction without losing candidates.
//!
//! The full randomized differential test against the retained brute-force
//! oracle lives in `collector/src/responsibility/evidence/correlator.rs`
//! (`indexed_path_matches_full_scan_oracle_on_randomized_streams`), where the
//! oracle can be switched on without exposing a production hook.

use mtagentlens::responsibility::evidence::EvidenceCorrelator;
use mtagentlens::responsibility::signals::SignalGraph;
use mtagentlens::responsibility::signals::signal_snapshot::ProcessExecInfo;
use mtagentlens::responsibility::types::{
    Action, ActionCandidateType, ActionId, ActionOutcome, CandidateDerivationMode, Intent,
    IntentAuthoritySource, IntentClass, IntentId, IntentParseState, MatchLevel, MessageId,
    NormalizedArg, ProcessId, SignalClass,
};

fn pid(id: u32, start: u64) -> ProcessId {
    ProcessId::new(id, start)
}

fn snapshot() -> std::sync::Arc<mtagentlens::responsibility::signals::SignalSnapshot> {
    let mut graph = SignalGraph::new();
    graph.observe_exec(
        pid(1, 1),
        pid(0, 0),
        ProcessExecInfo {
            comm: "init".into(),
            ..Default::default()
        },
        None,
        0,
    );
    // agent A -> build B -> child C (lineage); stranger D under init.
    for (child, parent, ts) in [
        (pid(100, 2), pid(1, 1), 2u64),
        (pid(101, 3), pid(100, 2), 3),
        (pid(102, 4), pid(101, 3), 4),
        (pid(200, 5), pid(1, 1), 5),
    ] {
        graph.observe_exec(
            child,
            parent,
            ProcessExecInfo {
                comm: "proc".into(),
                ..Default::default()
            },
            None,
            ts,
        );
    }
    graph.snapshot()
}

fn make_intent(process: ProcessId, tool: &str, args: Vec<NormalizedArg>, ts: u64) -> Intent {
    Intent {
        intent_id: IntentId::new(),
        process_id: process,
        message_id: MessageId::new(),
        tool_name: tool.into(),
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

fn make_action(process: ProcessId, args: Vec<NormalizedArg>, ts: u64) -> Action {
    Action {
        outcome: ActionOutcome::Succeeded,
        syscall_ret: Some(0),
        syscall_name: None,
        action_id: ActionId::new(),
        process_id: process,
        action_type: ActionCandidateType::FileRead,
        fd: None,
        normalized_args: args,
        derivation_mode: CandidateDerivationMode::Direct,
        signal_class: SignalClass::HighSignal,
        timestamp_ns: ts,
    }
}

fn path(value: &str) -> NormalizedArg {
    NormalizedArg::Path(value.into())
}

/// splitmix64: full-entropy hex, no long zero runs that would create fake L5
/// substring matches between adjacent slot numbers.
fn mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = value;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Frozen sequence: every `argument_matcher` level plus a lineage pair and a
/// no-link case. Expected levels are the pre-M2b streaming results.
#[test]
fn frozen_fixture_levels_and_links_match_pre_m2b_behavior() {
    let snapshot = snapshot();
    let mut correlator = EvidenceCorrelator::with_buffer_config(64, 120_000_000_000);
    let mut levels = Vec::new();
    let mut ts = 1_000u64;
    let mut tick = || {
        ts += 1_000;
        ts
    };

    // L1 path equality.
    correlator.on_intent(
        make_intent(pid(100, 2), "Read", vec![path("/etc/hosts")], tick()),
        &snapshot,
    );
    let evidence = correlator.on_action(
        make_action(pid(100, 2), vec![path("/etc/hosts")], tick()),
        &snapshot,
    );
    assert_eq!(evidence.len(), 1);
    levels.extend(evidence.iter().map(|ev| ev.match_level.clone()));

    // ProcessLineage: agent A types a build command, descendant C performs the
    // file read; no argument is shared.
    correlator.on_intent(
        make_intent(
            pid(100, 2),
            "Bash",
            vec![NormalizedArg::Command("make build".into())],
            tick(),
        ),
        &snapshot,
    );
    let evidence = correlator.on_action(
        make_action(pid(102, 4), vec![path("/tmp/output")], tick()),
        &snapshot,
    );
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].match_level, MatchLevel::ProcessLineage);
    levels.extend(evidence.iter().map(|ev| ev.match_level.clone()));

    // L3 path component containment.
    correlator.on_intent(
        make_intent(pid(100, 2), "Write", vec![path("/tmp/a")], tick()),
        &snapshot,
    );
    let evidence = correlator.on_action(
        make_action(pid(100, 2), vec![path("/tmp/a/bb")], tick()),
        &snapshot,
    );
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].match_level, MatchLevel::L3Containment);
    levels.extend(evidence.iter().map(|ev| ev.match_level.clone()));

    // Command↔path basename (L1Exact).
    correlator.on_intent(
        make_intent(
            pid(100, 2),
            "Bash",
            vec![NormalizedArg::Command("ls".into())],
            tick(),
        ),
        &snapshot,
    );
    let evidence = correlator.on_action(
        make_action(pid(100, 2), vec![path("/usr/bin/ls")], tick()),
        &snapshot,
    );
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].match_level, MatchLevel::L1Exact);
    levels.extend(evidence.iter().map(|ev| ev.match_level.clone()));

    // No link: a stranger process and an unrelated path.
    correlator.on_intent(
        make_intent(pid(100, 2), "Write", vec![path("/never/observed")], tick()),
        &snapshot,
    );
    let evidence = correlator.on_action(
        make_action(pid(200, 5), vec![path("/never/observed")], tick()),
        &snapshot,
    );
    assert!(evidence.is_empty());
    assert!(
        correlator
            .drain_diagnostics()
            .iter()
            .any(|diag| format!("{:?}", diag.reason).contains("CandidateNotAvailable"))
    );

    assert_eq!(
        levels,
        vec![
            MatchLevel::L1Exact,
            MatchLevel::ProcessLineage,
            MatchLevel::L3Containment,
            MatchLevel::L1Exact,
        ]
    );
    assert_eq!(correlator.correlation_count(), 4);
}

/// Short arguments are outside the 3-gram index and must use the fallback
/// bucket. The diagnostic counters must record that path (no silent gap).
#[test]
fn short_argument_fallback_is_visible_and_preserves_matches() {
    let snapshot = snapshot();
    let mut correlator = EvidenceCorrelator::with_buffer_config(64, 120_000_000_000);
    correlator.on_intent(
        make_intent(
            pid(100, 2),
            "Bash",
            vec![NormalizedArg::Command("py".into())],
            1_000,
        ),
        &snapshot,
    );
    let evidence = correlator.on_action(
        make_action(pid(100, 2), vec![path("/x/py")], 2_000),
        &snapshot,
    );
    assert_eq!(evidence.len(), 1, "short-arg fallback must still link");
    let diagnostics = correlator.index_diagnostics();
    assert_eq!(diagnostics["schema"], "mtagentlens.correlator-index/v1");
    let fallback_items = diagnostics["intents"]["fallback_items"].as_u64().unwrap()
        + diagnostics["actions"]["fallback_items"].as_u64().unwrap();
    assert!(
        fallback_items > 0,
        "fallback usage must be explicit: {diagnostics}"
    );
}

/// Ring eviction (buffer max 8) must not leave stale candidates: a long unique
/// stream always links exactly the intended pairs, the live index counters stay
/// in sync with the buffers, and rebuilds are counted.
#[test]
fn ring_eviction_rebuilds_without_changing_links() {
    let snapshot = snapshot();
    let mut correlator = EvidenceCorrelator::with_buffer_config(8, 120_000_000_000);
    let mut expected_links = 0u64;
    for index in 0..3_000u64 {
        let ts = 1_000 + index * 1_000;
        // Actions match the intent pushed immediately before them.
        let slot = if index % 2 == 0 { index } else { index - 1 };
        // 32 hex chars: 8-gram L5 collisions stay below the noise floor.
        let path = format!(
            "/x/{:016x}{:016x}.bin",
            mix(slot),
            mix(slot ^ 0xABCD_EF01_2345_6789)
        );
        if index % 2 == 0 {
            correlator.on_intent(
                make_intent(pid(100, 2), "Read", vec![NormalizedArg::Path(path)], ts),
                &snapshot,
            );
        } else {
            let evidence = correlator.on_action(
                make_action(pid(100, 2), vec![NormalizedArg::Path(path)], ts),
                &snapshot,
            );
            assert_eq!(evidence.len(), 1, "pair at slot {:?} must link", slot);
            expected_links += 1;
        }
    }
    assert_eq!(correlator.correlation_count(), expected_links);
    assert_eq!(correlator.intent_buffer_len(), 8);
    assert_eq!(correlator.action_buffer_len(), 8);
    let diagnostics = correlator.index_diagnostics();
    assert_eq!(
        diagnostics["intents"]["live_items"].as_u64().unwrap(),
        correlator.intent_buffer_len() as u64
    );
    assert_eq!(
        diagnostics["actions"]["live_items"].as_u64().unwrap(),
        correlator.action_buffer_len() as u64
    );
    assert!(
        diagnostics["intents"]["rebuilds"].as_u64().unwrap()
            + diagnostics["actions"]["rebuilds"].as_u64().unwrap()
            > 0,
        "ring eviction must trigger an index rebuild: {diagnostics}"
    );
    assert!(
        diagnostics["intents"]["dead_items"].as_u64().unwrap() > 0,
        "evictions must be counted: {diagnostics}"
    );
}
