#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
# Copyright (c) 2026 MtAgentLens Project
#
# Synthetic telemetry benchmark: cold projection, warm snapshot-read latency,
# RSS and response sizes for 12.5 MB / 200 MB / 1 GB events artifacts.
#
# Usage:
#   scripts/bench-telemetry.sh                      # 12.5 MB + 200 MB
#   scripts/bench-telemetry.sh --sizes "12.5 200"   # explicit sizes (MB)
#   scripts/bench-telemetry.sh --sizes "12.5 200 1000" --iters 300
#   scripts/bench-telemetry.sh --regen              # force artifact regeneration
#
# Evidence is written to $MTL_BENCH_DIR (default /tmp/mtl-bench-telemetry):
#   results.jsonl   one BENCH_RESULT JSON object per size
#   telemetry-<N>mb.log
#
# Targets (ADR-0023): warm p95 < 20 ms; cold < 5 s/GB; RSS <= 250 MB @200 MB.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
COLLECTOR_DIR="$REPO_ROOT/collector"
BENCH_DIR="${MTL_BENCH_DIR:-/tmp/mtl-bench-telemetry}"
SIZES_MB="12.5 200"
ITERS="${MTL_BENCH_ITERS:-200}"
REGEN=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --sizes) SIZES_MB="$2"; shift 2 ;;
    --iters) ITERS="$2"; shift 2 ;;
    --dir) BENCH_DIR="$2"; shift 2 ;;
    --regen) REGEN=1; shift ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

mkdir -p "$BENCH_DIR"
RESULTS="$BENCH_DIR/results.jsonl"
: > "$RESULTS"

command -v python3 >/dev/null 2>&1 || { echo "python3 is required" >&2; exit 1; }

generate_artifact() {
  local target_mb="$1" out="$2"
  python3 - "$target_mb" "$out" <<'PY'
import json, sys
target_mb = float(sys.argv[1])
out = sys.argv[2]
target_bytes = int(target_mb * 1024 * 1024)
base_ns = 1_700_000_000_000_000_000
sessions = 8
tools = ["Bash", "Read", "Write", "Grep", "Edit"]
cycles = 0
written = 0
with open(out, "w", encoding="utf-8") as handle:
    while written < target_bytes:
        session = cycles % sessions
        pid = 4001 + session * 10
        node = pid + 1
        ts = base_ns + cycles * 20_000_000
        ssl_ptr = 900_000 + (cycles % (sessions * 97))
        events = []
        if cycles % 50 == 0:
            events.append({
                "timestamp_ns": ts - 10_000_000, "pid": pid, "comm": "claude",
                "source": "process",
                "data": {"event": "EXEC", "pid": pid, "ppid": 1, "comm": "claude",
                         "filename": "/usr/local/bin/claude", "start_time_ns": base_ns + session * 1_000_000_000},
            })
            events.append({
                "timestamp_ns": ts - 9_000_000, "pid": node, "comm": "node",
                "source": "process",
                "data": {"event": "EXEC", "pid": node, "ppid": pid, "comm": "node",
                         "filename": "/usr/bin/node", "start_time_ns": base_ns + session * 1_000_000_000 + 1_000_000},
            })
        events.append({
            "timestamp_ns": ts, "pid": pid, "comm": "HTTP Client", "source": "http_parser",
            "data": {
                "tid": 900 + session, "message_type": "request",
                "first_line": "POST /v1/messages HTTP/1.1", "method": "POST", "path": "/v1/messages",
                "protocol": "HTTP/1.1", "status_code": None, "status_text": None,
                "headers": {"content-type": "application/json", "accept": "text/event-stream"},
                "body": "{}", "total_size": 480 + (cycles % 400), "has_body": True,
                "is_chunked": False, "content_length": 2, "original_source": "ssl", "raw_data": None,
                "captured_tls": {"connection_id": f"bench-conn-{ssl_ptr}", "tls_session": f"bench-tls-{ssl_ptr}",
                                 "ssl_ptr": ssl_ptr, "pid": pid, "start_time_ns": base_ns},
            },
        })
        tool = tools[cycles % len(tools)]
        events.append({
            "timestamp_ns": ts + 900_000_000, "pid": pid, "comm": "HTTP Client", "source": "http_parser",
            "data": {
                "tid": 900 + session, "message_type": "response",
                "first_line": "HTTP/1.1 200 OK", "method": None, "path": "/v1/messages",
                "protocol": "HTTP/1.1", "status_code": 200, "status_text": "OK",
                "headers": {"content-type": "application/json"}, "body": "{}", "total_size": 4096,
                "has_body": True, "is_chunked": True, "content_length": None,
                "original_source": "ssl", "raw_data": None,
                "call_observations": [{
                    "schema": "mtagentlens.call-observation/v1", "protocol": "anthropic",
                    "kind": "llm_response", "status": "completed", "model": "claude-opus-5-5",
                    "operation": "generate", "response_id": f"msg_bench_{cycles}",
                    "rpc_id": None, "input_tokens": 800 + (cycles % 3000), "output_tokens": 120 + (cycles % 900),
                    "cache_creation_input_tokens": None, "cache_read_input_tokens": cycles % 700,
                    "tool_names": [tool],
                    "tool_calls": [{"id": f"toolu_bench_{cycles}", "name": tool, "index": 0,
                                    "arguments_digest": f"{cycles:064x}"}],
                    "arguments_digest": None, "finish_reasons": ["tool_use"], "streaming": True,
                    "latency_ns": 900_000_000, "ttft_ns": 120_000_000,
                }],
                "captured_tls": {"connection_id": f"bench-conn-{ssl_ptr}", "tls_session": f"bench-tls-{ssl_ptr}",
                                 "ssl_ptr": ssl_ptr, "pid": pid, "start_time_ns": base_ns},
            },
        })
        events.append({
            "timestamp_ns": ts + 950_000_000, "pid": pid, "comm": "claude", "source": "file_access",
            "data": {"event": "FILE_OPEN", "filepath": f"/workspace/agent-app/src/module_{cycles % 97}.ts",
                     "access_type": "Read", "workspace_boundary": "inside", "risk_level": "low"},
        })
        if cycles % 3 == 0:
            events.append({
                "timestamp_ns": ts + 960_000_000, "pid": node, "comm": "node", "source": "process",
                "data": {"event": "NETWORK_CONNECT", "net_op": {"host": "api.anthropic.com", "port": 443},
                         "outcome": "ok"},
            })
        for event in events:
            line = json.dumps(event, separators=(",", ":")) + "\n"
            handle.write(line)
            written += len(line.encode())
        cycles += 1
print(f"generated {out}: {written / (1024*1024):.1f} MB, {cycles} cycles")
PY
}

artifact_path() {
  local target_mb="$1"
  local label="${target_mb//./_}"
  echo "$BENCH_DIR/telemetry-${label}mb.log"
}

run_bench() {
  local target_mb="$1"
  local artifact
  artifact="$(artifact_path "$target_mb")"
  if [[ "$REGEN" -eq 1 || ! -s "$artifact" ]]; then
    echo "▶ generating ${target_mb} MB artifact at $artifact"
    generate_artifact "$target_mb" "$artifact"
  else
    echo "▶ reusing $artifact ($(du -h "$artifact" | cut -f1))"
  fi
  echo "▶ projecting $(du -h "$artifact" | cut -f1) with $ITERS warm iterations"
  local output
  output="$(cd "$COLLECTOR_DIR" && \
    MTL_BENCH_ARTIFACT="$artifact" MTL_BENCH_ITERS="$ITERS" \
    cargo test --release --lib telemetry::runtime::tests::bench_projection_artifact -- --nocapture 2>&1)"
  local result
  result="$(printf '%s\n' "$output" | grep -o 'BENCH_RESULT .*' | head -1 | sed 's/^BENCH_RESULT //')"
  if [[ -z "$result" ]]; then
    echo "benchmark failed to produce a result; output tail:" >&2
    printf '%s\n' "$output" | tail -30 >&2
    exit 1
  fi
  printf '%s\n' "$result" >> "$RESULTS"
  printf '%s\n' "$result"
}

echo "telemetry benchmark → $BENCH_DIR (iters=$ITERS, sizes=[$SIZES_MB] MB)"
for size in $SIZES_MB; do
  run_bench "$size"
done

echo
echo "## telemetry benchmark results"
echo
echo "| artifact | cold | warm p50 | warm p95 | warm p99 | RSS | peak RSS | spans | spans gz | window_truncated |"
echo "|---|---|---|---|---|---|---|---|---|---|"
python3 - "$RESULTS" <<'PY'
import json, sys
rows = []
for line in open(sys.argv[1], encoding="utf-8"):
    line = line.strip()
    if not line:
        continue
    row = json.loads(line)
    rows.append(row)
    ratio = ""
    if row["spans_response_bytes"]:
        ratio = f'{row["spans_response_gzip_bytes"] * 100 / row["spans_response_bytes"]:.0f}%'
    print(
        f'| {row["artifact_mb"]:.1f} MB | {row["cold_ms"]:.0f} ms | '
        f'{row["warm_p50_us"]:.2f} µs | {row["warm_p95_us"]:.2f} µs | '
        f'{row["warm_p99_us"]:.2f} µs | {row["rss_mb"]:.0f} MB | '
        f'{row["peak_rss_mb"]:.0f} MB | {row["spans"]} | {ratio} | '
        f'{row["window_truncated"]} |'
    )
print()

fails = []
for row in rows:
    cold_s_per_gb = (row["cold_ms"] / 1000.0) / max(row["artifact_mb"] / 1024.0, 1e-9)
    if row["warm_p95_us"] >= 20_000:
        fails.append(f'{row["artifact_mb"]:.0f}MB warm p95 {row["warm_p95_us"]:.0f}us >= 20ms')
    # Cold cost is bounded by the 20k-event / 64MiB tail window, not by file
    # size, so a per-GB extrapolation is only meaningful for artifacts that
    # exceed the window. Smaller artifacts have a fixed ~0.4 s materialization.
    if row["artifact_mb"] >= 50 and cold_s_per_gb >= 5.0:
        fails.append(f'{row["artifact_mb"]:.0f}MB cold {cold_s_per_gb:.2f}s/GB >= 5s/GB')
    if row["artifact_mb"] >= 190 and row["artifact_mb"] <= 260 and row["rss_mb"] > 250:
        fails.append(f'{row["artifact_mb"]:.0f}MB RSS {row["rss_mb"]:.0f}MB > 250MB')
if fails:
    print("target check: FAIL")
    for failure in fails:
        print(f"  - {failure}")
else:
    print("target check: PASS (warm p95 <20ms, cold <5s/GB, RSS <=250MB @200MB)")
PY

echo
echo "raw results: $RESULTS"
