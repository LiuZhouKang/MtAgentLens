#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
# =============================================================================
# Rust test runner shared by `make test` and `scripts/verify.sh`
# =============================================================================
# `cargo test` compiles all test binaries and then runs them one at a time.
# Compilation is already incremental, so the only avoidable cost is the serial
# binary wait. This script runs the same binaries concurrently and keeps the
# same pass/fail/ignored accounting.
#
# Doc tests are compiled in the background while the binaries run; they are
# cheap but would otherwise add a visible serial tail to every gate run.
# =============================================================================
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PYTHON=${PYTHON:-python3}
if [ -x "$ROOT/env/.venv/bin/python" ] && [ "$PYTHON" = python3 ]; then
  PYTHON="$ROOT/env/.venv/bin/python"
fi
CARGO_LOCK=${CARGO_LOCK:-/tmp/mtagentlens-cargo.lock}
# Four harness threads is the sweet spot for the largest test binary: the
# database-heavy tests contend rather than scale above this, and it leaves the
# rest of the machine for the frontend job that verify.sh starts at the same
# time.
RUST_TEST_THREADS=${RUST_TEST_THREADS:-4}
export RUST_TEST_THREADS
WORK="$(mktemp -d "${TMPDIR:-/tmp}/mtagentlens-rust-tests.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

fail() {
  printf 'rust tests: %s\n' "$*" >&2
  exit 1
}

# ── Build test binaries ─────────────────────────────────────────────────────
if ! (cd "$ROOT/collector" \
      && flock "$CARGO_LOCK" cargo test --no-run --message-format=json \
           > "$WORK/build.json" 2> "$WORK/build.log"); then
  tail -30 "$WORK/build.log" >&2
  fail "cargo test --no-run failed (see above)"
fi

# ── Doc tests: start now, collect after the binaries ────────────────────────
(
  cd "$ROOT/collector" || exit 1
  flock "$CARGO_LOCK" cargo test --doc --quiet > "$WORK/doc.log" 2>&1
  printf '%s' "$?" > "$WORK/doc.rc"
) &
DOC_PID=$!

# ── Run every test binary concurrently ──────────────────────────────────────
"$PYTHON" - "$WORK/build.json" <<'PY'
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

bins = []
seen = set()
with open(sys.argv[1], encoding="utf-8", errors="replace") as handle:
    for line in handle:
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if (message.get("reason") == "compiler-artifact"
                and message.get("executable")
                and message.get("profile", {}).get("test")
                and message["executable"] not in seen):
            seen.add(message["executable"])
            bins.append(message["executable"])

if not bins:
    print("rust tests: no test executables were produced", file=sys.stderr)
    sys.exit(1)


threads = os.environ.get("RUST_TEST_THREADS")
command = ["--quiet"]
if threads:
    command.append(f"--test-threads={threads}")


def run(path):
    try:
        proc = subprocess.run(
            [path, *command], capture_output=True, text=True,
            errors="replace", timeout=600)
        return path, proc.returncode, proc.stdout + proc.stderr
    except subprocess.TimeoutExpired:
        return path, 124, "timed out after 600s"


passed = failed = ignored = 0
failures = []
workers = max(1, min(8, os.cpu_count() or 1, len(bins)))
with ThreadPoolExecutor(max_workers=workers) as pool:
    for path, rc, output in pool.map(run, bins):
        match = re.search(
            r"test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored",
            output)
        if match:
            passed += int(match.group(1))
            failed += int(match.group(2))
            ignored += int(match.group(3))
        if rc != 0:
            failures.append((path, output))

print(f"test binaries: {len(bins)}")
print(f"test result: {passed} passed; {failed} failed; {ignored} ignored")
for path, output in failures[:5]:
    print(f"FAILED {path}")
    print(output[-4000:])
sys.exit(1 if failures else 0)
PY
BIN_RC=$?

wait "$DOC_PID"
DOC_RC=$(cat "$WORK/doc.rc" 2>/dev/null || echo 1)
if [ "$DOC_RC" -eq 0 ]; then
  grep -E '^test result:' "$WORK/doc.log" | tail -1 | sed 's/^/doc tests: /'
else
  tail -20 "$WORK/doc.log" >&2
  printf 'rust tests: doc tests failed\n' >&2
fi

[ "$BIN_RC" -eq 0 ] && [ "$DOC_RC" -eq 0 ]
