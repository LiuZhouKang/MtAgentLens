#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
# Copyright (c) 2026 MtAgentLens Project
# Synthetic, local-only observability demo. No provider traffic, no root-only
# probes: it writes a bounded events artifact, starts the read-only HTTP server
# and (optionally) the terminal dashboard.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${MTAGENTLENS_BIN:-$ROOT/collector/build/debug/mtagentlens}"
PORT="${MTAGENTLENS_DEMO_PORT:-7395}"
LOG="${MTAGENTLENS_DEMO_LOG:-/tmp/mtagentlens-observability-demo.log}"
# The fixture is the single synthetic artifact shape shared with the Rust
# projection test (`collector/tests/fixtures/demo_observability_v1.json`). It
# contains paired HTTP request/response events (`captured_tls.ssl_ptr`), one
# `sse_processor` merged event with `first_content_time`, an MCP request/
# response pair (`rpc_id`), a process tree and file/network effects. All data
# is synthetic: the projection reports `source=events_artifact` and
# `synthetic_ids=true`.
FIXTURE="$ROOT/collector/tests/fixtures/demo_observability_v1.json"

if [[ ! -x "$BIN" ]]; then
  echo "missing $BIN; run: make build" >&2
  exit 1
fi

if [[ ! -f "$FIXTURE" ]]; then
  echo "missing synthetic fixture: $FIXTURE" >&2
  exit 1
fi
# Re-stamp the frozen fixture's timestamps to "10s ago" so the demo reads as
# a live run instead of a 2023 artifact. The fixture file itself stays static
# (it is a shape fixture); only the demo copy is shifted.
python3 - "$FIXTURE" "$LOG" <<'PY'
import json, sys, time

source, destination = sys.argv[1], sys.argv[2]
timestamp_keys = {
    "timestamp_ns",
    "start_time_ns",
    "start_time",
    "end_time",
    "first_content_time",
}
epoch_ns = 1_000_000_000_000_000_000

def collect(value, out):
    if isinstance(value, dict):
        for key, item in value.items():
            if key in timestamp_keys and isinstance(item, int) and item >= epoch_ns:
                out.append(item)
            collect(item, out)
    elif isinstance(value, list):
        for item in value:
            collect(item, out)

def shift(value, delta):
    if isinstance(value, dict):
        shifted = {}
        for key, item in value.items():
            if key in timestamp_keys and isinstance(item, int) and item >= epoch_ns:
                shifted[key] = item + delta
            else:
                shifted[key] = shift(item, delta)
        return shifted
    if isinstance(value, list):
        return [shift(item, delta) for item in value]
    return value

lines = [json.loads(line) for line in open(source, encoding="utf-8") if line.strip()]
timestamps = []
for line in lines:
    collect(line, timestamps)
delta = (time.time_ns() - 10_000_000_000) - min(timestamps)
with open(destination, "w", encoding="utf-8") as handle:
    for line in lines:
        handle.write(json.dumps(shift(line, delta)) + "\n")
print(f"wrote live-stamped synthetic artifact: {destination} ({len(lines)} events)")
PY

"$BIN" trace --ssl=false --process=false --system --server --server-port "$PORT" \
  --capture-only -o "$LOG" >/tmp/mtagentlens-observability-demo.out 2>&1 &
SERVER_PID=$!
cleanup() { kill "$SERVER_PID" 2>/dev/null || true; wait "$SERVER_PID" 2>/dev/null || true; }
trap cleanup EXIT INT TERM

for _ in $(seq 1 40); do
  if curl -sf "http://127.0.0.1:$PORT/api/runs/live/sessions" >/dev/null 2>&1; then
    break
  fi
  sleep 0.25
done

SESSION_ID=$(curl -s "http://127.0.0.1:$PORT/api/runs/live/sessions" \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"][0]["session_id"])' 2>/dev/null || true)
echo "Web:      http://127.0.0.1:$PORT/sessions?run=live"
echo "Sessions: curl -s http://127.0.0.1:$PORT/api/runs/live/sessions"
echo "Stats:    curl -s http://127.0.0.1:$PORT/api/runs/live/sessions/$SESSION_ID/stats"
echo "Spans:    curl -s http://127.0.0.1:$PORT/api/runs/live/sessions/$SESSION_ID/spans"
echo "Terminal: $BIN top --port $PORT"
echo

if [[ "${1:-}" == "--tui" ]]; then
  "$BIN" top --port "$PORT" --interval 2
  exit $?
fi

echo "Collector is running; press Ctrl-C to stop the demo."
wait "$SERVER_PID"
