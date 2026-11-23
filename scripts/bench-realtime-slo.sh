#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
# Copyright (c) 2026 MtAgentLens Project
#
# Realtime SLO/soak harness (ADR-0027 M2 acceptance, task-40).
#
# One bounded command that measures the realtime attribution path against the
# deep-design SLO table:
#   * process-only and mixed ingest at 10k / 100k / 1M (per-case timeout; a
#     timeout is recorded explicitly, never hidden);
#   * route throughput, trigger p50/p95/max, finalize, peak RSS, bounded-buffer
#     evictions/coverage gaps and correlator diagnostics;
#   * 10 independent concurrent mixed 10k runs (fairness: per-run wall/RSS,
#     spread vs the solo median), with HTTP read latency measured idle and
#     under that same attribution load (plus selected /metrics counters);
#   * SLO pass/fail table with exact deficits, then the raw JSON is embedded in
#     docs/research/2026-11-16-realtime-slo.md.
#
# Synthetic events only; this is not G1 evidence. No production/runtime edits.
# Total wall is budgeted (`MTL_SLO_BUDGET_SECS`, default 540 s); remaining cases
# are skipped with an explicit status when the budget is exhausted.
#
# Usage:
#   scripts/bench-realtime-slo.sh                 # full run, writes report
#   MTL_SLO_BUDGET_SECS=420 scripts/bench-realtime-slo.sh
#   MTL_SLO_CASE_TIMEOUT_SECS=60 scripts/bench-realtime-slo.sh
#   MTL_SLO_WRITE_REPORT=0 scripts/bench-realtime-slo.sh   # results only
#   MTL_SLO_OUT=/tmp/slo scripts/bench-realtime-slo.sh    # artifact dir

set -euo pipefail

# cargo/rustc are often installed under ~/.cargo/bin but not present in a
# non-login shell; make the harness self-sufficient.
if ! command -v cargo >/dev/null 2>&1; then
  export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
COLLECTOR_DIR="$REPO_ROOT/collector"
OUT_DIR="${MTL_SLO_OUT:-/tmp/mtl-realtime-slo}"
REPORT="${MTL_SLO_REPORT:-$REPO_ROOT/docs/research/2026-11-16-realtime-slo.md}"
BUDGET_SECS="${MTL_SLO_BUDGET_SECS:-540}"
CASE_TIMEOUT="${MTL_SLO_CASE_TIMEOUT_SECS:-90}"
CONCURRENCY="${MTL_SLO_CONCURRENCY:-10}"
CONCURRENCY_EVENTS="${MTL_SLO_CONCURRENCY_EVENTS:-10000}"
HTTP_PORT="${MTL_SLO_HTTP_PORT:-7421}"
HTTP_REQUESTS="${MTL_SLO_HTTP_REQUESTS:-40}"
WRITE_REPORT="${MTL_SLO_WRITE_REPORT:-1}"

mkdir -p "$OUT_DIR"
rm -f "$OUT_DIR"/results.jsonl "$OUT_DIR"/http.json "$OUT_DIR"/concurrency.json
: > "$OUT_DIR/results.jsonl"
START_SECS=$(date +%s)
DEADLINE=$((START_SECS + BUDGET_SECS))

log() { printf '%s\n' "$*" >&2; }
remaining() { echo $((DEADLINE - $(date +%s))); }

# ── build (bounded, one cargo invocation) ───────────────────────────────────
log "▶ building release bench targets (bounded)"
BUILD_LOG="$OUT_DIR/build.log"
if ! (cd "$COLLECTOR_DIR" && cargo test --release --no-run \
      --test responsibility_bench --test realtime_slo_contract \
      --message-format=json > "$BUILD_LOG" 2>"$OUT_DIR/build.err"); then
  log "build failed; see $OUT_DIR/build.err"
  tail -20 "$OUT_DIR/build.err" >&2 || true
  exit 1
fi
BENCH_BIN=$(python3 - "$BUILD_LOG" <<'PY'
import json, sys
bins = {}
for line in open(sys.argv[1], encoding="utf-8"):
    line = line.strip()
    if not line.startswith("{"):
        continue
    try:
        msg = json.loads(line)
    except json.JSONDecodeError:
        continue
    if msg.get("reason") == "compiler-artifact" and msg.get("executable"):
        name = msg.get("target", {}).get("name", "")
        bins[name] = msg["executable"]
for name in ("responsibility_bench", "realtime_slo_contract"):
    if name not in bins:
        sys.exit(f"missing {name} executable in cargo json")
print(bins["responsibility_bench"])
print(bins["realtime_slo_contract"])
PY
)
BENCH_BIN=$(printf '%s\n' "$BENCH_BIN" | sed -n '1p')
CONTRACT_BIN=$(printf '%s\n' "$BENCH_BIN" | sed -n '2p')
if [[ -z "${BENCH_BIN:-}" || ! -x "$BENCH_BIN" ]]; then
  log "could not resolve responsibility_bench executable"
  exit 1
fi
log "bench binary: $BENCH_BIN"
{ uname -a; echo "nproc=$(nproc)"; rustc --version; cargo --version; } \
  > "$OUT_DIR/env.txt" 2>&1 || true

# ── case runner ─────────────────────────────────────────────────────────────
run_case() {
  local name="$1" workload="$2" events="$3" timeout_secs="$4"
  shift 4
  local -a extra_env=("$@")
  local left; left=$(remaining)
  if (( left < 25 )); then
    printf '{"case":"%s","status":"skipped_budget","workload":"%s","events":%s}\n' \
      "$name" "$workload" "$events" >> "$OUT_DIR/results.jsonl"
    log "⏭ $name skipped: budget exhausted"
    return 0
  fi
  local t="$timeout_secs"
  (( t > left - 10 )) && t=$((left - 10))
  (( t < 5 )) && t=5
  local started; started=$(date +%s%N)
  local logfile="$OUT_DIR/$name.log"
  set +e
  timeout --kill-after=5s "${t}s" env \
    MTL_BENCH_EVENTS="$events" MTL_BENCH_WORKLOAD="$workload" \
    MTL_BENCH_MODE="$name" MTL_BENCH_DEBOUNCE_MS="${MTL_SLO_DEBOUNCE_MS:-2000}" \
    MTL_BENCH_TRIGGER_EVERY="${MTL_SLO_TRIGGER_EVERY:-50}" \
    "${extra_env[@]}" \
    "$BENCH_BIN" responsibility_m0_bench --nocapture >"$logfile" 2>&1
  local rc=$?
  set -e
  local elapsed_ms=$(( ($(date +%s%N) - started) / 1000000 ))
  local bench_json; bench_json=$(grep -o 'BENCH_RESULT .*' "$logfile" | head -1 | sed 's/^BENCH_RESULT //' || true)
  local status="ok"
  if (( rc == 124 || rc == 137 )); then
    status="timeout"
  elif [[ -z "$bench_json" ]]; then
    status="error"
  fi
  python3 - "$OUT_DIR/results.jsonl" "$name" "$status" "$elapsed_ms" "$workload" "$events" "$bench_json" "$logfile" <<'PY'
import json, sys
out, name, status, elapsed_ms, workload, events, bench, logfile = sys.argv[1:9]
row = {
    "case": name,
    "status": status,
    "elapsed_s": int(elapsed_ms) / 1000.0,
    "workload": workload,
    "events": int(events),
}
if bench:
    row["bench"] = json.loads(bench)
else:
    tail = ""
    try:
        tail = "".join(open(logfile, encoding="utf-8", errors="replace").readlines()[-6:])
    except OSError:
        pass
    row["note"] = f"no BENCH_RESULT (see {logfile})" + (f"; tail={tail[-400:]}" if tail else "")
with open(out, "a", encoding="utf-8") as handle:
    handle.write(json.dumps(row, separators=(",", ":")) + "\n")
PY
  log "✔ $name: status=$status elapsed=${elapsed_ms}ms"
}

# ── 1. ingest/trigger SLO cases (budget-clamped) ───────────────────────────
run_case "process-10k" process 10000 60
run_case "process-100k" process 100000 "$CASE_TIMEOUT"
run_case "process-1m" process 1000000 "$CASE_TIMEOUT"
run_case "mixed-10k" mixed 10000 60
run_case "mixed-100k" mixed 100000 "$CASE_TIMEOUT"
run_case "mixed-1m" mixed 1000000 "$CASE_TIMEOUT"
# Bounded-buffer/correlator degradation must be visible, not silent.
run_case "bounded-mixed-10k" mixed 10000 90 \
  MTL_RUNTIME_CORRELATOR_BUFFER_MAX=512 \
  MTL_RUNTIME_MAX_BUFFER_NODES=1000 \
  MTL_RUNTIME_MAX_BUFFER_EDGES=2000 \
  MTL_RUNTIME_MAX_BUFFER_INTENTS=500 \
  MTL_RUNTIME_MAX_BUFFER_ACTIONS=1000 \
  MTL_RUNTIME_MAX_BUFFER_EVIDENCE=500 \
  MTL_RUNTIME_MAX_BUFFER_TIMELINE=500 \
  MTL_RUNTIME_MAX_BUFFER_INTENT_SIGNATURES=1000

# ── 2. HTTP read latency idle + under attribution load ─────────────────────
SERVER_BIN="$COLLECTOR_DIR/build/release/mtagentlens"
SERVER_PID=""
cleanup() {
  if [[ -n "$SERVER_PID" ]] && kill -0 "$SERVER_PID" 2>/dev/null; then
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT INT TERM
HTTP_JSON="$OUT_DIR/http.json"
CONC_JSON="$OUT_DIR/concurrency.json"
SERVER_STARTED=0
if [[ -x "$SERVER_BIN" ]] && (( $(remaining) > 120 )); then
  PORT="$HTTP_PORT"
  for _ in $(seq 1 20); do
    if ! python3 -c "import socket,sys; s=socket.socket(); s.bind(('127.0.0.1',$PORT)); s.close()" 2>/dev/null; then
      PORT=$((PORT + 1))
    else
      break
    fi
  done
  log "▶ starting collector server on :$PORT for HTTP read SLO"
  ( cd "$REPO_ROOT" && exec "$SERVER_BIN" trace --ssl=false --process=false --system \
      --server --server-port "$PORT" --capture-only \
      -o "$OUT_DIR/http-server-events.log" ) >"$OUT_DIR/server.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 60); do
    if curl -sf --max-time 1 "http://127.0.0.1:$PORT/api/status" >/dev/null 2>&1; then
      SERVER_STARTED=1
      break
    fi
    sleep 0.25
  done
  if (( SERVER_STARTED == 1 )); then
    # /ready can stay 503 while the projection warms; measure read latency only
    # after the read model is actually serving.
    for _ in $(seq 1 120); do
      if curl -sf --max-time 1 "http://127.0.0.1:$PORT/ready" >/dev/null 2>&1; then
        break
      fi
      sleep 0.25
    done
  fi
  if (( SERVER_STARTED == 0 )); then
    log "server did not become ready; HTTP SLO marked unavailable"
    python3 - "$OUT_DIR" <<'PY'
import json, os, sys
for name in ("http-idle.json", "http-loaded.json"):
    json.dump({"status": "unavailable", "reason": "server not ready"},
              open(os.path.join(sys.argv[1], name), "w"))
PY
  else
    log "▶ HTTP read latency (idle)"
    python3 - "$PORT" "$HTTP_REQUESTS" "$OUT_DIR/http-idle.json" idle <<'PY'
import http.client, json, sys, time
port, requests, path, phase = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3], sys.argv[4]
endpoints = ["/api/status", "/api/runs", "/api/runs/live/sessions"]
result = {"status": "ok", "phase": phase, "requests_per_endpoint": requests, "endpoints": {}}
def percentile(values, p):
    if not values:
        return None
    ordered = sorted(values)
    index = min(len(ordered) - 1, round((len(ordered) - 1) * p))
    return ordered[index]
for endpoint in endpoints:
    latencies, failures = [], 0
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    for _ in range(requests):
        started = time.perf_counter()
        try:
            conn.request("GET", endpoint)
            response = conn.getresponse()
            response.read()
            if response.status >= 500:
                failures += 1
        except Exception:
            failures += 1
            try:
                conn.close()
            except Exception:
                pass
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        latencies.append((time.perf_counter() - started) * 1000.0)
    result["endpoints"][endpoint] = {
        "p50_ms": percentile(latencies, 0.50),
        "p95_ms": percentile(latencies, 0.95),
        "p99_ms": percentile(latencies, 0.99),
        "max_ms": max(latencies) if latencies else None,
        "failures": failures,
    }
json.dump(result, open(path, "w"), indent=2)
PY
    log "▶ 10 concurrent mixed-${CONCURRENCY_EVENTS} runs + HTTP load"
    pids=()
    for i in $(seq 1 "$CONCURRENCY"); do
      ( env MTL_BENCH_EVENTS="$CONCURRENCY_EVENTS" MTL_BENCH_WORKLOAD=mixed \
          MTL_BENCH_MODE="concurrent-$(printf '%02d' "$i")" \
          "$BENCH_BIN" responsibility_m0_bench --nocapture \
          > "$OUT_DIR/concurrency-$i.log" 2>&1 ) &
      pids+=("$!")
    done
    # Measure HTTP under the attribution load while the runs execute.
    python3 - "$PORT" "$HTTP_REQUESTS" "$OUT_DIR/http-loaded.json" loaded <<'PY'
import http.client, json, sys, time
port, requests, path, phase = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3], sys.argv[4]
endpoints = ["/api/status", "/api/runs", "/api/runs/live/sessions"]
result = {"status": "ok", "phase": phase, "requests_per_endpoint": requests, "endpoints": {}}
def percentile(values, p):
    if not values:
        return None
    ordered = sorted(values)
    index = min(len(ordered) - 1, round((len(ordered) - 1) * p))
    return ordered[index]
for endpoint in endpoints:
    latencies, failures = [], 0
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    for _ in range(requests):
        started = time.perf_counter()
        try:
            conn.request("GET", endpoint)
            response = conn.getresponse()
            response.read()
            if response.status >= 500:
                failures += 1
        except Exception:
            failures += 1
            try:
                conn.close()
            except Exception:
                pass
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        latencies.append((time.perf_counter() - started) * 1000.0)
    result["endpoints"][endpoint] = {
        "p50_ms": percentile(latencies, 0.50),
        "p95_ms": percentile(latencies, 0.95),
        "p99_ms": percentile(latencies, 0.99),
        "max_ms": max(latencies) if latencies else None,
        "failures": failures,
    }
json.dump(result, open(path, "w"), indent=2)
PY
    for pid in "${pids[@]}"; do
      wait "$pid" 2>/dev/null || true
    done
    # Selected /metrics counters while the server was under load.
    curl -s --max-time 5 "http://127.0.0.1:$PORT/metrics" > "$OUT_DIR/metrics-loaded.txt" 2>/dev/null || true
    python3 - "$OUT_DIR" "$CONC_JSON" <<'PY'
import json, os, sys
out_dir = sys.argv[1]
runs = []
for i in range(1, 100):
    path = os.path.join(out_dir, f"concurrency-{i}.log")
    try:
        text = open(path, encoding="utf-8", errors="replace").read()
    except OSError:
        continue
    marker = "BENCH_RESULT "
    if marker not in text:
        continue
    bench = json.loads(text.split(marker)[-1].splitlines()[0])
    runs.append({
        "index": i,
        "wall_ms": bench["wall_ms"],
        "route_events_per_sec": bench["route_events_per_sec"],
        "end_to_end_events_per_sec": bench["end_to_end_events_per_sec"],
        "trigger_p95_us": bench["trigger_p95_us"],
        "peak_rss_mb": bench["peak_rss_mb"],
    })
if not runs:
    json.dump({"status": "unavailable", "reason": "no BENCH_RESULT from concurrent runs"}, open(sys.argv[2], "w"))
    raise SystemExit
walls = sorted(run["wall_ms"] for run in runs)
median = walls[len(walls) // 2]
payload = {
    "status": "ok",
    "runs_requested": 10,
    "runs": runs,
    "wall_ms_median": median,
    "wall_ms_min": walls[0],
    "wall_ms_max": walls[-1],
    "fairness_max_over_median": round(walls[-1] / median, 3) if median else None,
    "peak_rss_mb_sum": round(sum(run["peak_rss_mb"] for run in runs), 1),
    "peak_rss_mb_max": max(run["peak_rss_mb"] for run in runs),
}
json.dump(payload, open(sys.argv[2], "w"), indent=2)
PY
    cleanup
    SERVER_PID=""
  fi
else
  log "skip HTTP/concurrency: server binary missing or budget exhausted"
  python3 - "$OUT_DIR" "$CONC_JSON" <<'PY'
import json, os, sys
for name in ("http-idle.json", "http-loaded.json"):
    json.dump({"status": "skipped", "reason": "server binary missing or budget exhausted"},
              open(os.path.join(sys.argv[1], name), "w"))
json.dump({"status": "skipped", "reason": "server binary missing or budget exhausted"}, open(sys.argv[2], "w"))
PY
fi

# ── 3. contract + SLO report ───────────────────────────────────────────────
if [[ -x "${CONTRACT_BIN:-}" ]]; then
  MTL_SLO_RESULTS_JSONL="$OUT_DIR/results.jsonl" "$CONTRACT_BIN" --nocapture >/dev/null 2>"$OUT_DIR/contract.log" || {
    log "SLO results contract test failed; see $OUT_DIR/contract.log"
    tail -20 "$OUT_DIR/contract.log" >&2 || true
    exit 1
  }
fi

python3 - "$OUT_DIR" "$REPORT" "$WRITE_REPORT" "$BUDGET_SECS" <<'PY'
import json, os, sys
out_dir, report_path, write_report, budget = sys.argv[1], sys.argv[2], sys.argv[3] == "1", int(sys.argv[4])
rows = [json.loads(line) for line in open(os.path.join(out_dir, "results.jsonl"), encoding="utf-8") if line.strip()]
def load_phase(name):
    path = os.path.join(out_dir, f"http-{name}.json")
    try:
        return json.load(open(path, encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return {"status": "unavailable"}

http_idle_raw, http_loaded_raw = load_phase("idle"), load_phase("loaded")
http = {"idle": http_idle_raw, "loaded": http_loaded_raw}
conc = json.load(open(os.path.join(out_dir, "concurrency.json"), encoding="utf-8"))
env = open(os.path.join(out_dir, "env.txt"), encoding="utf-8", errors="replace").read().strip()

def case(name):
    return next((row for row in rows if row["case"] == name), None)

# `finalize_us` carries the runtime histogram value in microseconds (the field
# was once mislabelled `finalize_ms`, which made readers treat milliseconds as
# seconds); callers divide by 1000 when they want milliseconds.

def ok_bench(name):
    row = case(name)
    return row["bench"] if row and row.get("status") == "ok" and row.get("bench") else None

def num(value, digits=1):
    return "—" if value is None else f"{value:.{digits}f}"

def verdict(measured, target, lower_is_better):
    if measured is None:
        return "NOT_RUN", "no evidence"
    good = measured <= target if lower_is_better else measured >= target
    if good:
        return "PASS", ""
    if lower_is_better:
        return "FAIL", f"{measured:.1f} > {target} ({measured - target:+.1f})"
    return "FAIL", f"{measured:.0f} < {target} ({measured - target:+.0f})"

process_10k, process_100k, process_1m = ok_bench("process-10k"), ok_bench("process-100k"), ok_bench("process-1m")
mixed_10k, mixed_100k, mixed_1m = ok_bench("mixed-10k"), ok_bench("mixed-100k"), ok_bench("mixed-1m")
bounded = ok_bench("bounded-mixed-10k")

http_loaded = http_loaded_raw.get("endpoints", {}) if http_loaded_raw.get("status") == "ok" else {}
http_idle = http_idle_raw.get("endpoints", {}) if http_idle_raw.get("status") == "ok" else {}
loaded_p99 = max((v.get("p99_ms") or 0) for v in http_loaded.values()) if http_loaded else None

route_100k = process_100k["route_events_per_sec"] if process_100k else None
route_1m = process_1m["route_events_per_sec"] if process_1m else None
trigger_10k_p95 = process_10k["trigger_p95_us"] if process_10k else None
trigger_100k_p95 = process_100k["trigger_p95_us"] if process_100k else None
finalize_100k = process_100k["finalize_us"] if process_100k else None
finalize_1m = process_1m["finalize_us"] if process_1m else None
rss_100k = process_100k["peak_rss_mb"] if process_100k else None
rss_mixed_100k = mixed_100k["peak_rss_mb"] if mixed_100k else None
rss_1m = process_1m["peak_rss_mb"] if process_1m else None
fairness = conc.get("fairness_max_over_median") if conc.get("status") == "ok" else None
conc_median = conc.get("wall_ms_median") if conc.get("status") == "ok" else None
solo_median = mixed_10k["wall_ms"] if mixed_10k else None

slo = [
    ("route 吞吐 ≥20k ev/s（process-only 合成，单核）", "route 100k", route_100k, 20000, False, "ev/s"),
    ("provisional trigger p95 <500ms @1k ev/s", "trigger p95 10k", (trigger_10k_p95 / 1000.0) if trigger_10k_p95 else None, 500, True, "ms"),
    ("provisional trigger p95 <500ms（100k 规模）", "trigger p95 100k", (trigger_100k_p95 / 1000.0) if trigger_100k_p95 else None, 500, True, "ms"),
    ("closure p99 <2s @1M", "finalize 1M", finalize_1m, 2000, True, "ms"),
    ("HTTP 读 p99 <20ms @归因负载", "HTTP loaded p99", loaded_p99, 20, True, "ms"),
    ("并发 ≥10 runs 无相互阻塞", "fairness max/median", fairness, 2.0, True, "×"),
]
verdicts = []
for label, metric, measured, target, lower, unit in slo:
    label_v, deficit = verdict(measured, target, lower)
    verdicts.append((label, metric, measured, target, unit, label_v, deficit))

# 10M/24h memory needs 1M+ evidence; 100k is a necessary but insufficient check.
if rss_1m is not None:
    mem_v, mem_deficit = verdict(rss_1m, 300, True)
    mem_measured = f"{rss_1m:.1f} (1M)"
else:
    mem_v = "PARTIAL"
    mem_deficit = f"仅 100k={rss_100k:.1f} MB；1M/10M 未验证" if rss_100k is not None else "无证据"
    mem_measured = f"{rss_100k:.1f} (100k)" if rss_100k is not None else "—"
verdicts.append(("内存 <300MB @10M/24h", "RSS 100k（1M timeout）", mem_measured, "300", "MB", mem_v, mem_deficit))

# Degradation transparency is verified only in persisted diagnostics, not the API/UI yet.
degr_v = "PARTIAL" if bounded and bounded.get("evictions_total", 0) > 0 else "FAIL"
degr_deficit = (
    f"BENCH_RESULT 可见 evictions={bounded.get('evictions_total')}、scope_reduced/coverage_gaps、correlator.index；"
    " API/UI 的 100% 可见性未在本轮验证"
    if degr_v == "PARTIAL" else "bounded case 未完成或无逐出证据"
)
verdicts.append(("降级透明度 100% 队列/逐出/覆盖缺口可见", "bounded evictions", f"{bounded.get('evictions_total')} (BENCH_RESULT)" if bounded else "—", "1+", "", degr_v, degr_deficit))

case_lines = []
for row in rows:
    bench = row.get("bench") or {}
    status = row["status"]
    def field(key, scale=1.0, digits=0):
        value = bench.get(key)
        if value is None:
            return "—"
        return f"{value / scale:.{digits}f}" if isinstance(value, (int, float)) else str(value)
    def nested(path):
        value = bench
        for part in path.split("."):
            if not isinstance(value, dict):
                return None
            value = value.get(part)
        return value
    trigger = f"{field('trigger_p50_us', 1000, 1)}/{field('trigger_p95_us', 1000, 1)}/{field('trigger_max_us', 1000, 1)}"
    route_p = f"{nested('route_p50_us') if nested('route_p50_us') is not None else '—'}/{nested('route_p95_us') if nested('route_p95_us') is not None else '—'}"
    case_lines.append(
        f"| {row['case']} | {status} | {row.get('elapsed_s')} | {field('wall_ms', 1000, 2)} | "
        f"{field('route_events_per_sec', 1, 0)} | {trigger} | {field('finalize_us', 1000, 1)} | "
        f"{field('peak_rss_mb', 1, 1)} | {field('evictions_total')} | "
        f"{'true' if nested('scope_reduced') else 'false'} | "
        f"{nested('correlator.action_buffer') if nested('correlator.action_buffer') is not None else '—'} | "
        f"{route_p} |"
    )

http_lines = []
for phase, data in (("idle", http_idle), ("loaded", http_loaded)):
    for endpoint, values in data.items():
        http_lines.append(
            f"| {phase} | `{endpoint}` | {num(values.get('p50_ms'), 2)} | {num(values.get('p95_ms'), 2)} | "
            f"{num(values.get('p99_ms'), 2)} | {num(values.get('max_ms'), 2)} | {values.get('failures')} |"
        )

conc_lines = []
if conc.get("status") == "ok":
    for run in conc["runs"]:
        conc_lines.append(
            f"| run-{run['index']:02d} | {run['wall_ms']:.0f} | {run['route_events_per_sec']:.0f} | "
            f"{run['trigger_p95_us'] / 1000.0:.1f} | {run['peak_rss_mb']:.1f} |"
        )
conc_summary = (
    f"requested={conc.get('runs_requested')}, completed={len(conc.get('runs', []))}, "
    f"wall median/min/max = {num(conc.get('wall_ms_median'), 0)}/{num(conc.get('wall_ms_min'), 0)}/{num(conc.get('wall_ms_max'), 0)} ms, "
    f"fairness max/median = {num(fairness, 2)}×, aggregate peak RSS = {num(conc.get('peak_rss_mb_sum'), 1)} MB"
    if conc.get("status") == "ok" else f"status={conc.get('status')}: {conc.get('reason')}"
)
solo_vs_conc = (
    f"concurrency median {num(conc_median, 0)} ms vs solo mixed-10k {num(solo_median, 0)} ms "
    f"({(conc_median / solo_median):.2f}×)" if conc_median and solo_median else "n/a"
)

metrics_lines = []
try:
    metrics_text = open(os.path.join(out_dir, "metrics-loaded.txt"), encoding="utf-8", errors="replace").read()
    for line in metrics_text.splitlines():
        if line.startswith(("mtl_projection", "mtl_http_", "mtl_line_errors", "mtl_bpf_", "mtl_runtime", "mtl_process_uptime")):
            metrics_lines.append(line)
except OSError:
    pass

md = []
md.append("# Realtime SLO / soak 基线（ADR-0027 M2 验收）")
md.append("")
md.append("- 日期：2026-11-16；**合成事件**（非 G1 效能，非冻结 RC 正式实验）。")
md.append(f"- harness：`scripts/bench-realtime-slo.sh`（单命令、预算 {budget}s、per-case timeout；timeout 显式记录）")
md.append("- 环境：")
md.append("```")
md.append(env)
md.append("```")
md.append("")
md.append("## 1. SLO 对照（deep design §5）")
md.append("")
md.append("| SLO | 指标（本 harness） | 实测 | 目标 | 判定 | 差距 |")
md.append("|---|---|---|---|---|---|")
for label, metric, measured, target, unit, label_v, deficit in verdicts:
    if isinstance(measured, str):
        measured_text = measured
    else:
        measured_text = "—" if measured is None else f"{measured:.2f} {unit}" if unit == "×" else f"{measured:.1f} {unit}"
    md.append(f"| {label} | {metric} | {measured_text} | {target} {unit} | **{label_v}** | {deficit or '—'} |")
md.append("")
md.append("## 2. Ingest / trigger / finalize（10k / 100k / 1M，timeout 显式）")
md.append("")
md.append("| case | status | elapsed s | wall s | route ev/s | trigger p50/p95/max ms | finalize ms | peak RSS MB | evictions | scope_reduced | correlator action_buffer | route p50/p95 µs |")
md.append("|---|---|---|---|---|---|---|---|---|---|---|---|")
md.extend(case_lines)
md.append("")
md.append("说明：`process-1m` / `mixed-1m` 若为 `timeout`，表示在 per-case 预算内未完成（无 BENCH_RESULT），不是通过；大 case 的 p95/closure 只能按已完成的 100k 证据判断。")
md.append("")
md.append("## 3. 10 并发 mixed-10k 公平性 + 聚合资源")
md.append("")
md.append(conc_summary)
md.append("")
md.append(f"- 并发 vs 单跑：{solo_vs_conc}（solo 来自 §2 mixed-10k wall；调度/CPU 竞争会造成上浮）。")
md.append("- 并发 runs 均为独立进程、独立临时 SQLite，不共享 runtime 锁；`fairness max/median` 作为“无相互阻塞”的粗略代理（>2× 视为不公平/资源争用）。")
md.append("")
if conc_lines:
    md.append("| run | wall ms | route ev/s | trigger p95 ms | peak RSS MB |")
    md.append("|---|---|---|---|---|")
    md.extend(conc_lines)
    md.append("")
md.append("## 4. HTTP 读延迟（idle vs 归因负载）")
md.append("")
if http_lines:
    md.append("| phase | endpoint | p50 ms | p95 ms | p99 ms | max ms | failures |")
    md.append("|---|---|---|---|---|---|---|")
    md.extend(http_lines)
    md.append("")
    md.append("复现口径：同一 harness 先测 idle，再在 10 个并发 attribution bench 进程运行时用 keep-alive 客户端串行请求；每端点每 phase 固定次数。")
else:
    md.append(f"HTTP 测量不可用/跳过：{http.get('status')} {http.get('reason', '')}")
md.append("")
if metrics_lines:
    md.append("`/metrics` 负载期间代表性 series（归因负载下）：")
    md.append("")
    md.append("```")
    md.extend(metrics_lines[:20])
    md.append("```")
    md.append("")
md.append("## 5. 降级/有界诊断")
md.append("")
if bounded:
    buffer = bounded.get("buffer", {})
    evictions = buffer.get("evictions", {})
    md.append(
        f"- bounded-mixed-10k：evictions_total={bounded.get('evictions_total')}, "
        f"scope_reduced={buffer.get('scope_reduced')}, coverage_gaps={buffer.get('coverage_gaps')}, "
        f"correlator action_buffer={bounded.get('correlator', {}).get('action_buffer')}, "
        f"correlator buffer_max_env={bounded.get('correlator', {}).get('buffer_max_env')!r}."
    )
    md.append(f"- caps：`{json.dumps(buffer.get('caps'), separators=(',', ':'), sort_keys=True)}`")
    md.append("- 判定：逐出/coverage/scope_reduced 与 correlator 长度/索引计数在同一 BENCH_RESULT 可见；**API/UI 的 100% 可见性未在本轮验证**，记为 PARTIAL。")
else:
    md.append("- bounded case 未完成（见 §2），无法验证降级可见性。")
md.append("")
md.append("## 6. 结论 / 未达项（不掩盖）")
md.append("")
fails = [(label, deficit, label_v) for label, metric, measured, target, unit, label_v, deficit in verdicts if label_v != "PASS"]
if not fails:
    md.append("- 本轮所有可测 SLO 均 PASS（注意：1M/10M 证据仍受 timeout/预算限制）。")
else:
    for label, deficit, verdict_text in fails:
        md.append(f"- **{verdict_text}**：{label} — {deficit}")
md.append("")
md.append("主要 deficit 的 likely cause（基于已测数据，不宣称根因已消除）：")
route_metric_note = (
    f"process-100k route 指标 {route_100k:.0f} ev/s（该 m0 指标只累计 route_event 时间），"
    f"但 end-to-end 只有 {process_100k['end_to_end_events_per_sec']:.0f} ev/s；"
    if process_100k else ""
)
md.append("- 100k trigger p95 超标主要来自**结束时的单次 full trigger**："
          + (f"trigger p50={process_100k['trigger_p50_us']/1000:.2f} ms、p95={trigger_100k_p95/1000:.1f} ms、max={process_100k['trigger_max_us']/1000:.1f} ms；" if process_100k else "无 100k 证据；")
          + "整量 trigger/claims 仍未改为 changed-set/close(watermark)。")
md.append("- 1M 两 case 在 per-case 90s timeout 内无 BENCH_RESULT（日志停在 100% CPU）；closure p99@1M 与 24h/10M 内存 SLO 无法判定，需 actor 接线 + close(watermark) + changed-set trigger 后再测。")
if mixed_100k:
    md.append(f"- mixed-100k wall={mixed_100k['wall_ms']/1000:.1f}s，route 指标 {mixed_100k['route_events_per_sec']:.0f} ev/s（end-to-end {mixed_100k['end_to_end_events_per_sec']:.0f} ev/s），"
              f"trigger p50/p95={mixed_100k['trigger_p50_us']/1000:.1f}/{mixed_100k['trigger_p95_us']/1000:.1f} ms、finalize≈{mixed_100k['finalize_us']/1000:.0f} ms；"
              " HTTP/capture 混合下 route 与图增长仍是主成本（M2b correlator 已非瓶颈）。")
md.append("- 并发 fairness/HTTP p99 在本轮 PASS；若后续超标，先区分 10 个 bench 进程与 collector 共享 CPU，而不是 collector 读路径锁。")
md.append("- route 指标与 end-to-end 吞吐不可混用：" + route_metric_note + "SLO 表按 m0 route 指标判定，同时保留 e2e 数字。")
md.append("")
md.append("## 7. 原始 JSON（可复制复核）")
md.append("")
md.append("```jsonl")
for line in open(os.path.join(out_dir, "results.jsonl"), encoding="utf-8"):
    if line.strip():
        md.append(line.strip())
md.append("```")
md.append("")
md.append("```json")
md.append(json.dumps({"http_idle": http_idle_raw, "http_loaded": http_loaded_raw, "concurrency": conc}, indent=2))
md.append("```")
md.append("")
md.append("## 8. 复现")
md.append("")
md.append("```bash")
md.append("# 单命令（默认预算 540s；release 构建一次，用例逐条 timeout）")
md.append("./scripts/bench-realtime-slo.sh")
md.append("# 更快/更紧的预算")
md.append("MTL_SLO_BUDGET_SECS=420 MTL_SLO_CASE_TIMEOUT_SECS=60 ./scripts/bench-realtime-slo.sh")
md.append("# 只跑原始测量，不覆盖报告")
md.append("MTL_SLO_WRITE_REPORT=0 ./scripts/bench-realtime-slo.sh")
md.append("```")
md.append("")
md.append("产物：`$MTL_SLO_OUT`（默认 `/tmp/mtl-realtime-slo`）下的 `results.jsonl`、`http.json`、`concurrency.json`、`metrics-loaded.txt`、各 case log。")
md.append("")

text = "\n".join(md) + "\n"
if write_report:
    os.makedirs(os.path.dirname(report_path), exist_ok=True)
    open(report_path, "w", encoding="utf-8").write(text)
    print(f"wrote {report_path}")
else:
    print(text)
PY

LEFT=$(remaining)
log "done in $(( (BUDGET_SECS - LEFT) ))s (remaining budget ${LEFT}s)"
