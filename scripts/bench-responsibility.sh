#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
# Copyright (c) 2026 MtAgentLens Project
#
# ADR-0027 M0 stress benchmark for the responsibility runtime live path.
#
# Drives collector/tests/responsibility_bench.rs (a real, env-gated test) through
# `ResponsibilityRuntime::process` — the production analyzer loop — so trigger
# cadence includes the M0 coalescing policy:
#   * every event-count trigger request is coalesced: at most one full trigger
#     per debounce / MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS;
#   * zero debounce = count-trigger only (deterministic fixed-trigger cases);
#   * a huge debounce = ingest-only (no time trigger; one final flush);
#   * MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS=0 reproduces the pre-M0 force-trigger
#     loop (for before/after evidence only — never at 100k, it is quadratic).
#
# Reports per case: wall, route throughput, trigger count/p50/p95/p99/max,
# trigger requests/coalesced, finalize ms, buffer occupancy, evictions,
# scope_reduced, peak RSS, DB size. Synthetic events are not G1 evidence.
#
# Usage:
#   scripts/bench-responsibility.sh                     # default cases
#   scripts/bench-responsibility.sh --full-1m           # also 1M rate-limited default
#   scripts/bench-responsibility.sh --skip-force-trigger
#   MTL_BENCH_DIR=/tmp/mtl-resp-bench scripts/bench-responsibility.sh
#
# Artifacts: $MTL_BENCH_DIR/responsibility-results.jsonl

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
COLLECTOR_DIR="$REPO_ROOT/collector"
BENCH_DIR="${MTL_BENCH_DIR:-/tmp/mtl-bench-responsibility}"
FULL_1M=0
SKIP_FORCE=0
SKIP_1M_INGEST=0
DEFAULT_100K=0
DEFAULT_CORRELATOR=(
  MTL_RUNTIME_CORRELATOR_BUFFER_MAX=512
)
M2B=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --full-1m) FULL_1M=1; shift ;;
    --default-100k) DEFAULT_100K=1; shift ;;
    --m2b) M2B=1; shift ;;
    --skip-force-trigger) SKIP_FORCE=1; shift ;;
    --skip-1m-ingest) SKIP_1M_INGEST=1; shift ;;
    --dir) BENCH_DIR="$2"; shift 2 ;;
    -h|--help) sed -n '2,28p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

mkdir -p "$BENCH_DIR"
RESULTS="$BENCH_DIR/responsibility-results.jsonl"
: > "$RESULTS"

run_case() {
  local label="$1" events="$2" debounce="$3" trigger_every="$4"
  shift 4
  local -a extra_env=("$@")
  echo "▶ ${label}: events=${events} debounce=${debounce}ms trigger_every=${trigger_every}" >&2
  local output result
  output="$(cd "$COLLECTOR_DIR" && \
    env MTL_BENCH_EVENTS="$events" MTL_BENCH_DEBOUNCE_MS="$debounce" \
        MTL_BENCH_TRIGGER_EVERY="$trigger_every" MTL_BENCH_MODE="$label" \
        "${extra_env[@]}" \
    cargo test --release --test responsibility_bench responsibility_m0_bench \
      -- --nocapture 2>&1)"
  result="$(printf '%s\n' "$output" | grep -o 'BENCH_RESULT .*' | head -1 | sed 's/^BENCH_RESULT //')"
  if [[ -z "$result" ]]; then
    echo "benchmark failed for ${label}; output tail:" >&2
    printf '%s\n' "$output" | tail -30 >&2
    exit 1
  fi
  printf '%s\n' "$result" >> "$RESULTS"
}

# A. Rate-limited live-like default (production correlator defaults: 10k/120s).
# The default correlator working set makes route cost ~O(buffer); 10k finishes
# quickly, 100k is optional (`--default-100k`) because it takes minutes.
run_case "default-10k" 10000 2000 50
if [[ "$DEFAULT_100K" -eq 1 ]]; then
  run_case "default-100k" 100000 2000 50
fi

# A2. High-rate 100k with a bounded correlator working set: proves the M0
# trigger policy is linear (wall ~events) once the route-side O(buffer) floor
# is reduced. 100k vs 200k ingest-only below is the linearity check.
run_case "high-rate-coalesced-100k" 100000 2000 50 "${DEFAULT_CORRELATOR[@]}"

# B. Ingest-only: no time trigger, huge count threshold; one final flush.
run_case "ingest-only-100k" 100000 3600000 1000000000 "${DEFAULT_CORRELATOR[@]}"
run_case "ingest-only-200k" 200000 3600000 1000000000 "${DEFAULT_CORRELATOR[@]}"
if [[ "$SKIP_1M_INGEST" -eq 0 ]]; then
  run_case "ingest-only-1m" 1000000 3600000 1000000000 "${DEFAULT_CORRELATOR[@]}"
fi

# C. Trigger-cost scaling at fixed trigger count (10 count triggers + final flush).
for events in 1000 10000 50000; do
  every=$((events / 10))
  [[ "$every" -lt 1 ]] && every=1
  run_case "fixed-trigger-${events}" "$events" 0 "$every"
done

# D. Bounded-buffer stress: tiny caps must evict with witnesses, no panic.
run_case "bounded-100k" 100000 2000 50 \
  "${DEFAULT_CORRELATOR[@]}" \
  MTL_RUNTIME_MAX_BUFFER_NODES=1000 \
  MTL_RUNTIME_MAX_BUFFER_EDGES=2000 \
  MTL_RUNTIME_MAX_BUFFER_INTENTS=500 \
  MTL_RUNTIME_MAX_BUFFER_ACTIONS=1000 \
  MTL_RUNTIME_MAX_BUFFER_EVIDENCE=500 \
  MTL_RUNTIME_MAX_BUFFER_TIMELINE=500 \
  MTL_RUNTIME_MAX_BUFFER_INTENT_SIGNATURES=1000

# E. Pre-M0 force-trigger loop (before/after evidence). 10k and 20k only:
# 100k never completes within a sane budget (the 18:44 M0 run was killed after
# ~13 min at 100% CPU with no result).
if [[ "$SKIP_FORCE" -eq 0 ]]; then
  run_case "legacy-force-trigger-10k" 10000 2000 50 MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS=0
  run_case "legacy-force-trigger-20k" 20000 2000 50 MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS=0
fi

# M2b (task-31): COW snapshot + changed-set trigger matrix. Request-only uses a
# fixed trigger count (10) so wall changes are attributable to route/snapshot;
# process-only keeps the rate-limited live path. Bounded: one case per run.
if [[ "$M2B" -eq 1 ]]; then
  for events in 1000 2000 4000 10000 50000 100000; do
    every=$((events / 10))
    [[ "$every" -lt 1 ]] && every=1
    run_case "m2b-request-${events}" "$events" 0 "$every" \
      MTL_BENCH_WORKLOAD=request "${DEFAULT_CORRELATOR[@]}"
  done
  for events in 1000 2000 4000 10000 50000 100000; do
    run_case "m2b-process-${events}" "$events" 2000 50 MTL_BENCH_WORKLOAD=process
  done
fi

# F. Optional: rate-limited default at 1M (after the M0 fix this is linear in
# events for routing; finalize cost still scales with graph/claims).
if [[ "$FULL_1M" -eq 1 ]]; then
  run_case "default-1m" 1000000 2000 50
fi

echo
echo "## responsibility runtime M0 benchmark"
echo
echo "| case | events | wall (s) | route ev/s | triggers (req/coal) | trigger p50/p95/p99/max (ms) | finalize (ms) | peak RSS (MB) | DB (MB) | evictions | scope_reduced |"
echo "|---|---|---|---|---|---|---|---|---|---|---|"
python3 - "$RESULTS" <<'PY'
import json, sys
rows = [json.loads(line) for line in open(sys.argv[1], encoding="utf-8") if line.strip()]
def ms(value):
    return "—" if value is None else f"{value/1000:.2f}"
for row in rows:
    print(
        f'| {row["mode"]} | {row["events"]} | {row["wall_ms"]/1000:.2f} | '
        f'{row["route_events_per_sec"]:.0f} | '
        f'{row["triggers"]} ({row["trigger_requests"]}/{row["triggers_coalesced"]}) | '
        f'{ms(row["trigger_p50_us"])}/{ms(row["trigger_p95_us"])}/{ms(row["trigger_p99_us"])}/{ms(row["trigger_max_us"])} | '
        f'{(row["finalize_ms"] or 0)/1000:.1f} | {row["peak_rss_mb"]:.1f} | '
        f'{row["db_bytes"]/1048576:.1f} | {row["evictions_total"]} | '
        f'{str(row["scope_reduced"]).lower()} |'
    )
print()
bounded = [row for row in rows if row["mode"].startswith("bounded")]
for row in bounded:
    assert row["evictions_total"] > 0, "bounded mode must exercise eviction counters"
if bounded:
    print("bounded mode evictions:", ", ".join(str(row["evictions_total"]) for row in bounded))
print(f"raw results: {sys.argv[1]}")
PY
