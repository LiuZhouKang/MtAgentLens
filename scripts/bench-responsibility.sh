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
#   scripts/bench-responsibility.sh --concurrency 8 --concurrency-events 500000
#   MTL_BENCH_DIR=/tmp/mtl-resp-bench scripts/bench-responsibility.sh
#
# `--concurrency N` runs N isolated instances at once (each on its own pinned
# core and its own temp DB) and reports aggregate throughput plus scaling
# efficiency. This is the only way to measure whether the runtime degrades when
# several collectors share a host — the per-instance numbers alone cannot show
# contention. Results land in $MTL_BENCH_DIR/concurrency.json.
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
# taskset execs its argument directly, so it needs an absolute path: a login shell
# may have ~/.cargo/bin on PATH while this script's environment does not.
CARGO_BIN="${CARGO_BIN:-$(command -v cargo || echo "$HOME/.cargo/bin/cargo")}"
DEFAULT_CORRELATOR=(
  MTL_RUNTIME_CORRELATOR_BUFFER_MAX=512
)
M2B=0
CONCURRENCY=0
CONCURRENCY_EVENTS=500000

while [[ $# -gt 0 ]]; do
  case "$1" in
    --full-1m) FULL_1M=1; shift ;;
    --default-100k) DEFAULT_100K=1; shift ;;
    --m2b) M2B=1; shift ;;
    --skip-force-trigger) SKIP_FORCE=1; shift ;;
    --skip-1m-ingest) SKIP_1M_INGEST=1; shift ;;
    --dir) BENCH_DIR="$2"; shift 2 ;;
    --concurrency) CONCURRENCY="$2"; shift 2 ;;
    --concurrency-events) CONCURRENCY_EVENTS="$2"; shift 2 ;;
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

# Concurrency: N isolated instances, each pinned to a distinct physical core.
#
# Sibling hyperthreads are skipped deliberately: on this host cpu0/cpu1 are the
# two threads of one physical core, so pinning to 0..N-1 would put pairs of
# instances on shared execution units and silently halve the apparent scaling.
pick_cores() {
  local want="$1"
  # Prefer one thread per physical core, and prefer the fastest cores: this host
  # mixes P-cores (5.2-5.4 GHz) with E-cores (3.9 GHz), so including E-cores makes
  # a "8 instances" run silently average two different machines.
  local -a cores
  mapfile -t cores < <(
    for cpu in $(seq 0 63); do
      [[ -d /sys/devices/system/cpu/cpu$cpu/topology ]] || continue
      max_freq=$(cat /sys/devices/system/cpu/cpu$cpu/cpufreq/cpuinfo_max_freq 2>/dev/null || echo 0)
      core_id=$(cat /sys/devices/system/cpu/cpu$cpu/topology/core_id 2>/dev/null || echo "")
      [[ -z "$core_id" ]] && continue
      echo "$core_id $cpu $max_freq"
    done | sort -k1,1n -k3,3nr | awk '!seen[$1]++ {print $2}'
  )
  if [[ ${#cores[@]} -lt $want ]]; then
    echo "only ${#cores[@]} distinct physical cores available, need $want" >&2
    return 1
  fi
  printf '%s\n' "${cores[@]:0:$want}"
}

run_concurrency() {
  local instances="$1" events="$2"
  local -a cores
  mapfile -t cores < <(pick_cores "$instances") || exit 1
  echo "▶ concurrency=${instances} events=${events} cores=${cores[*]}" >&2
  local outdir="$BENCH_DIR/concurrency-${instances}"
  rm -rf "$outdir"; mkdir -p "$outdir"
  local i
  for i in $(seq 0 $((instances - 1))); do
    ( cd "$COLLECTOR_DIR" && \
      env MTL_BENCH_EVENTS="$events" MTL_BENCH_DEBOUNCE_MS=2000 \
          MTL_BENCH_TRIGGER_EVERY=50 MTL_BENCH_MODE="concurrency-${instances}" \
      taskset -c "${cores[$i]}" "$CARGO_BIN" test --release --test responsibility_bench \
        responsibility_m0_bench -- --nocapture > "$outdir/out${i}.log" 2>&1 ) &
  done
  wait
  python3 - "$outdir" "$instances" "$events" "$BENCH_DIR/concurrency.json" <<'PYEOF'
import json, pathlib, sys
outdir, instances, events, dest = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
rows = []
for path in sorted(pathlib.Path(outdir).glob("out*.log")):
    for line in path.read_text(errors="replace").splitlines():
        if "BENCH_RESULT " in line:
            rows.append(json.loads(line.split("BENCH_RESULT ", 1)[1]))
            break
if len(rows) != instances:
    raise SystemExit(f"expected {instances} results, got {len(rows)}")
total = sum(row["route_events_per_sec"] for row in rows)
worst_wall = max(row["wall_ms"] for row in rows)
record = {
    "instances": instances,
    "events_per_instance": events,
    "total_route_events_per_sec": total,
    "per_instance_route": [round(r["route_events_per_sec"]) for r in rows],
    "wall_ms": [round(r["wall_ms"]) for r in rows],
    "worst_wall_ms": round(worst_wall),
    "peak_rss_mb_total": round(sum(r.get("peak_rss_mb", 0) for r in rows)),
    "dropped_before_writer": [r["persistence"]["dropped_before_writer"] for r in rows],
    "write_failures": [r["persistence"]["write_failures"] for r in rows],
    "storage_exhausted": [r["persistence"]["storage_exhausted"] for r in rows],
}
pathlib.Path(dest).write_text(json.dumps(record, indent=1) + "\n")
print(json.dumps(record, indent=1))
PYEOF
}

if [[ "$CONCURRENCY" -gt 0 ]]; then
  run_concurrency "$CONCURRENCY" "$CONCURRENCY_EVENTS"
  exit 0
fi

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
        f'{(row["finalize_us"] or 0)/1000:.1f} | {row["peak_rss_mb"]:.1f} | '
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
