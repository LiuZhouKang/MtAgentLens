// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Contract check for the realtime SLO/soak harness output.
//!
//! The harness (`scripts/bench-realtime-slo.sh`) writes one JSON object per
//! case to `$MTL_SLO_RESULTS_JSONL`. This test validates that the run covered
//! the required workloads, that every successful case carries the fields the
//! SLO table needs, and that timeouts are explicit (never a silent missing
//! row). It exits immediately when the env var is unset, so the normal test
//! suite stays fast.

use serde_json::Value;

const REQUIRED_CASES: &[&str] = &[
    "process-10k",
    "process-100k",
    "process-1m",
    "mixed-10k",
    "mixed-100k",
    "mixed-1m",
    "bounded-mixed-10k",
];

#[test]
fn slo_results_cover_required_cases_and_fields() {
    let Ok(path) = std::env::var("MTL_SLO_RESULTS_JSONL") else {
        eprintln!("SLO_CONTRACT_SKIP: set MTL_SLO_RESULTS_JSONL to validate a harness run");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("read SLO results JSONL");
    let mut by_case = std::collections::BTreeMap::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let value: Value = serde_json::from_str(line).expect("each line is JSON");
        let case = value["case"].as_str().expect("case name").to_string();
        assert!(
            matches!(value["status"].as_str(), Some("ok" | "timeout" | "error")),
            "case {case} has an explicit status"
        );
        if value["status"] == "ok" {
            let bench = &value["bench"];
            for field in [
                "wall_ms",
                "route_events_per_sec",
                "peak_rss_mb",
                "finalize_us",
                "triggers",
            ] {
                assert!(
                    bench.get(field).is_some(),
                    "case {case} missing bench.{field}"
                );
            }
            for field in ["route_p95_us", "trigger_p50_us", "trigger_p95_us"] {
                assert!(bench[field].is_u64(), "case {case} missing bench.{field}");
            }
            assert!(
                bench["buffer"]["evictions"]["total"].is_u64(),
                "case {case} missing bounded-buffer eviction counter"
            );
            assert!(
                bench["correlator"]["action_buffer"].is_u64(),
                "case {case} missing correlator diagnostics"
            );
        }
        by_case.insert(case, value["status"].as_str().unwrap_or("?").to_string());
    }
    for required in REQUIRED_CASES {
        assert!(
            by_case.contains_key(*required),
            "harness must emit a row for {required}; got {:?}",
            by_case.keys().collect::<Vec<_>>()
        );
    }
    // The two 10k cases must complete; larger cases may be explicit timeouts.
    for case in ["process-10k", "mixed-10k", "bounded-mixed-10k"] {
        assert_eq!(by_case.get(case).map(String::as_str), Some("ok"), "{case}");
    }
}
