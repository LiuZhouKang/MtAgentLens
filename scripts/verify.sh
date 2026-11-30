#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
# =============================================================================
# MtAgentLens — default verification entry point
# =============================================================================
# One command for product source, contracts, eBPF and the frontend. Independent
# work (Rust, frontend, eBPF) runs concurrently so the gate stays usable during
# development.
#
#     ./scripts/verify.sh
#
# Research/evidence suites (compare/, env/, tools/annotator/, GT, FuxiBench) are
# opt-in through the pytest command documented in scripts/README.md; they are too
# slow and too context-bound to run on every product change.
#
# Two rules for anything added here:
#   1. A guard must first assert that the thing it inspects EXISTS and is
#      non-empty, otherwise it passes while checking nothing.
#   2. Where debt is real and not yet payable, use an explicit *budget* that can
#      only decrease, never a blanket disabling.
# =============================================================================
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
PYTHON=${PYTHON:-python3}
if [ -x "$ROOT/env/.venv/bin/python" ] && [ "$PYTHON" = python3 ]; then
  PYTHON="$ROOT/env/.venv/bin/python"
fi
CARGO_LOCK=${CARGO_LOCK:-/tmp/mtagentlens-cargo.lock}

FAILED=0
note()  { printf '\n\033[1m── %s\033[0m\n' "$*"; }
ok()    { printf '  \033[32mPASS\033[0m %s\n' "$*"; }
bad()   { printf '  \033[31mFAIL\033[0m %s\n' "$*"; FAILED=1; }
budget() { # budget <name> <actual> <max> <hint>
  if [ "$2" -le "$3" ]; then
    ok "$1: $2 (budget $3)"
  else
    bad "$1: $2 exceeds budget $3 — $4"
  fi
}

# ── Budgets. Each may only be *lowered*. ─────────────────────────────────────
CLIPPY_BUDGET=${CLIPPY_BUDGET:-12}    # cargo clippy --lib --bins, short format
IGNORED_BUDGET=${IGNORED_BUDGET:-3}    # tests that need a real binary or live OpenClaw
# ─────────────────────────────────────────────────────────────────────────────

# ── Preflight: cargo ────────────────────────────────────────────────────────
note "preflight  cargo"
if ! command -v cargo >/dev/null 2>&1; then
  for candidate in "${CARGO_HOME:-$HOME/.cargo}/bin/cargo" "$HOME/.cargo/bin/cargo" /usr/local/cargo/bin/cargo; do
    if [ -x "$candidate" ]; then
      PATH="$(dirname "$candidate"):$PATH"; export PATH
      ok "cargo resolved from $candidate (it was not on PATH)"
      break
    fi
  done
fi
if ! command -v cargo >/dev/null 2>&1; then
  bad "cargo not found: install Rust (https://rustup.rs) or add \$HOME/.cargo/bin to PATH"
  exit 1
fi
ok "cargo $(cargo --version 2>/dev/null | awk '{print $2}')"

# ── Preflight: embedded binaries ────────────────────────────────────────────
# `collector/src/framework/binary_extractor.rs` embeds these three binaries
# with `include_bytes!`. A fresh clone has no `.output/bin/`, so every Rust gate
# fails before it can diagnose anything. Build them once here.
note "preflight  embedded eBPF binaries"
if (cd bpftools && make .output/bin/tls_capture .output/bin/stdiocap .output/bin/process \
      >/tmp/verify_bpf_build.log 2>&1); then
  ok "embedded eBPF binaries built"
else
  tail -20 /tmp/verify_bpf_build.log
  bad "failed to build the embedded eBPF binaries (see /tmp/verify_bpf_build.log)"
fi

if ldd bpftools/.output/bin/tls_capture 2>/dev/null | grep -q libasan; then
  bad "embedded eBPF helpers are ASAN-instrumented; build with 'make -C bpftools all'"
else
  ok "embedded eBPF helpers are production builds (no ASAN)"
fi

# ── Independent jobs ────────────────────────────────────────────────────────
# The frontend does not share build state with Rust or eBPF. Start its three
# checks now and collect them after the Rust gates, so wall time is roughly
# max(Rust, frontend) instead of their sum.
note "starting  frontend checks in background"
( cd frontend && npm run -s lint > /tmp/verify_frontend_lint.log 2>&1 ) &
FRONTEND_LINT_PID=$!
( cd frontend && npm run -s type-check > /tmp/verify_frontend_type.log 2>&1 ) &
FRONTEND_TYPE_PID=$!
( cd frontend && npm test > /tmp/verify_frontend_test.log 2>&1 ) &
FRONTEND_TEST_PID=$!

# ── Rust: format ────────────────────────────────────────────────────────────
note "rustfmt"
if (cd collector && flock "$CARGO_LOCK" cargo fmt -- --check > /tmp/verify_rustfmt.log 2>&1); then
  ok "cargo fmt -- --check is clean"
else
  head -20 /tmp/verify_rustfmt.log
  bad "cargo fmt -- --check reported diffs (see /tmp/verify_rustfmt.log)"
fi

# ── Rust: clippy ────────────────────────────────────────────────────────────
note "clippy (budget)"
# Only product targets (lib + bins), the same set `make lint` gates with
# `-D warnings`. Test targets are compiled by `cargo test`, so linting them here
# would compile them twice and mostly re-report long-standing test-only style
# debt. Cargo only emits diagnostics for crates it actually recompiles: a cached
# run prints no warnings, while a source change recompiles the crate and reports
# any new warning. Force a recount with `cargo clean -p mtagentlens` if needed.
CLIPPY_OUT=$(
  cd collector && flock "$CARGO_LOCK" cargo clippy --lib --bins --message-format=short 2>&1
)
CLIPPY_RC=$?
CLIPPY_N=$(printf '%s\n' "$CLIPPY_OUT" | grep -c ': warning:')
printf '%s\n' "$CLIPPY_OUT" > /tmp/verify_clippy.log
if [ "$CLIPPY_RC" -ne 0 ] || grep -qE '^error(\[|:)' <<< "$CLIPPY_OUT"; then
  printf '%s\n' "$CLIPPY_OUT" | grep -E '^error' | head -10
  bad "clippy reported a compile error (see above)"
else
  budget "clippy warnings" "${CLIPPY_N:-0}" "$CLIPPY_BUDGET" \
    "fix the new lint, or justify a per-item #[allow] with a reason and lower nothing else"
fi

# ── Rust: optional mimalloc feature compiles ────────────────────────────────
note "mimalloc feature"
if (cd collector && flock "$CARGO_LOCK" cargo check --features mimalloc --lib --bins > /tmp/verify_mimalloc.log 2>&1); then
  ok "cargo check --features mimalloc"
else
  tail -20 /tmp/verify_mimalloc.log
  bad "mimalloc feature build failed"
fi

# ── Rust: memory budget (bounded buffers) ──────────────────────────────────
note "memory budget"
# The 300MB product target used to live only in documentation, so the four
# unbounded-growth defects fixed on 2026-11-18 could be reintroduced silently.
#
# The budgets here are deliberately *tighter* than the 300MB product target.
# At 300k events mixed measures ~129MB (6 runs: 127.7-129.7MB, 1.6% spread), so
# a 300MB budget would leave 2.4x headroom and let a ~25MB regression pass
# unnoticed. The tighter numbers keep ~1.4x margin over observed steady state
# while still catching a regression of ~50MB.
#
# Two workloads are gated because they have different holders: `mixed` exercises
# the general path, `request` is the path that carried the TLS-session leak
# (measured 464MB before the fix). A mixed-only gate would not notice that class
# of regression returning.
#
# The 300MB product target is validated separately by the long-form runs
# recorded in docs/research/2026-11-16-realtime-slo.md (1M-20M); these gates
# guard the *shape* (bounded buffers), not the absolute product number.
MEMORY_GATE_EVENTS="${MTL_VERIFY_RSS_EVENTS:-300000}"

memory_gate() {
  local workload="$1" budget_mb="$2" log="/tmp/verify_memory_${1}.log"
  if (cd collector && \
      MTL_BENCH_RSS_BUDGET_MB="$budget_mb" \
      MTL_BENCH_EVENTS="$MEMORY_GATE_EVENTS" \
      MTL_BENCH_WORKLOAD="$workload" \
      MTL_BENCH_DEBOUNCE_MS=2000 \
      MTL_BENCH_TRIGGER_EVERY=50 \
      MTL_RUNTIME_CORRELATOR_BUFFER_MAX=512 \
      cargo test --release --test responsibility_bench responsibility_m0_bench \
        -- --nocapture > "$log" 2>&1); then
    ok "${workload}-${MEMORY_GATE_EVENTS} peak RSS <= ${budget_mb}MB"
  else
    grep -E "exceeds the|panicked" "$log" | head -3
    bad "${workload} peak RSS exceeded ${budget_mb}MB (see $log)"
  fi
}

memory_gate mixed "${MTL_VERIFY_RSS_BUDGET_MB:-180}"

# `request` is gated by a *differential*, not an absolute budget.
#
# Its absolute peak at 300k is noisy (11 runs: 121.9-151.9MB, 22% spread), so any
# absolute budget loose enough to avoid false positives (~240MB) is also too loose
# to notice the TLS-session leak returning (~12MB at this size). The leak is a
# function of *distinct connections*, so comparing "many connections" against
# "one connection" isolates it: measured 141-150MB vs 111-114MB, a 30-39MB
# spread that would grow by ~12MB if the session table leaked again.
#
# The budget is on the difference, with 1.5x margin over the observed worst case.
memory_peak_mb() {
  local fixed_conn="$1" events="$2"
  # Parse in a small Python helper file-free way: no nested quotes, so the
  # single-quoted program stays valid shell.
  (cd collector && \
    MTL_BENCH_FIXED_CONN="$fixed_conn" MTL_BENCH_EVENTS="$events" \
    MTL_BENCH_WORKLOAD=request MTL_BENCH_DEBOUNCE_MS=2000 \
    MTL_BENCH_TRIGGER_EVERY=50 MTL_RUNTIME_CORRELATOR_BUFFER_MAX=512 \
    cargo test --release --test responsibility_bench responsibility_m0_bench \
      -- --nocapture 2>&1) | python3 -c '
import json, sys
marker = "BENCH_RESULT "
for line in sys.stdin:
    if marker in line:
        row = json.loads(line.split(marker, 1)[1])
        print("%.1f" % row["peak_rss_mb"])
        break
'
}

memory_diff_gate() {
  local events="$1" budget_mb="$2"
  local many fixed delta
  many="$(memory_peak_mb 0 "$events")"
  fixed="$(memory_peak_mb 1 "$events")"
  if [ -z "$many" ] || [ -z "$fixed" ]; then
    bad "request differential memory gate could not read both runs (many='$many' fixed='$fixed')"
    return
  fi
  delta="$(python3 -c "print(f'{float('$many') - float('$fixed'):.1f}')")"
  if python3 -c "import sys; sys.exit(0 if float('$delta') <= float('$budget_mb') else 1)"; then
    ok "request-${events} per-connection cost ${delta}MB <= ${budget_mb}MB"
  else
    bad "request per-connection cost ${delta}MB exceeds ${budget_mb}MB — a per-session table is probably unbounded again"
  fi
}

memory_diff_gate "$MEMORY_GATE_EVENTS" "${MTL_VERIFY_RSS_DIFF_BUDGET_MB:-60}"

# CPU-work regression gate for the TLS bookkeeping.
#
# Throughput is not gateable here: five identical runs measured 178k-209k ev/s
# (17% spread). `tls_bound_probes` counts the exact number of map entries the
# bound check walks, so a regression to per-event rescans becomes a deterministic
# failure instead of a flaky timing assertion. Before the fix this counter grew
# with (events x live sessions) and cost ~50% of the mixed bench's CPU.
note "CPU work: TLS bound check"
if (cd collector && \
    cargo test --release --lib enforce_tls_bound_does_not_walk \
      -- --nocapture > /tmp/verify_tls_work.log 2>&1 && \
    cargo test --release --lib observe_tls_does_not_rescan \
      -- --nocapture >> /tmp/verify_tls_work.log 2>&1 && \
    cargo test --release --lib evicting_the_oldest_session \
      -- --nocapture >> /tmp/verify_tls_work.log 2>&1); then
  ok "TLS bookkeeping does not walk the session map per event or per eviction"
else
  grep -E "walked|took|panicked" /tmp/verify_tls_work.log | head -3
  bad "TLS bound check is rescanning live sessions per event (see /tmp/verify_tls_work.log)"
fi

# Database write rate.
#
# The database has no retention policy: 72.6MB per 1M events means a 24h run at
# 21k ev/s writes ~132GB. Retention is a product decision that needs an ADR, but
# the *rate* must be guarded, or a change that widens rows per event would go
# unnoticed until production disks fill.
#
# Bytes-per-event is a much cleaner signal than peak RSS: measured 107.3-107.5
# over 5 runs (0.2% spread) versus 1.6-22% for memory. A 130 B/event budget
# (1.21x) therefore catches a +21% row-width regression without false positives.
if (cd collector && \
    MTL_BENCH_DB_BYTES_PER_EVENT="${MTL_VERIFY_DB_BYTES_PER_EVENT:-130}" \
    MTL_BENCH_EVENTS="$MEMORY_GATE_EVENTS" \
    MTL_BENCH_WORKLOAD=mixed \
    MTL_BENCH_DEBOUNCE_MS=2000 \
    MTL_BENCH_TRIGGER_EVERY=50 \
    MTL_RUNTIME_CORRELATOR_BUFFER_MAX=512 \
    cargo test --release --test responsibility_bench responsibility_m0_bench \
      -- --nocapture > /tmp/verify_db_rate.log 2>&1); then
  ok "mixed-${MEMORY_GATE_EVENTS} DB write rate <= ${MTL_VERIFY_DB_BYTES_PER_EVENT:-130} B/event"
else
  grep -E "B/event|panicked" /tmp/verify_db_rate.log | head -3
  bad "DB write rate grew (see /tmp/verify_db_rate.log)"
fi

# ── Rust: tests ─────────────────────────────────────────────────────────────
note "rust tests"
# The shared runner builds once, runs every test binary concurrently and
# compiles doc tests in the background. `make test-rust` calls the same script,
# so the fast and full local paths cannot drift apart.
if ./scripts/run-rust-tests.sh > /tmp/verify_rust_tests.log 2>&1; then
  SUMMARY=$(grep -E '^test result:' /tmp/verify_rust_tests.log | tail -1)
  ok "$SUMMARY"
  DOC_LINE=$(grep -E '^doc tests:' /tmp/verify_rust_tests.log | tail -1)
  [ -n "$DOC_LINE" ] && ok "$DOC_LINE"
  IGNORED_N=$(printf '%s\n' "$SUMMARY" | sed -n 's/.* \([0-9]\+\) ignored$/\1/p')
  budget "ignored tests" "${IGNORED_N:-0}" "$IGNORED_BUDGET" \
    "an ignored test is accepted debt, not a solution"

  BARE=$(grep -rn '#\[ignore\]' --include='*.rs' collector/src collector/tests 2>/dev/null || true)
  if [ -z "$BARE" ]; then
    ok "every #[ignore] carries a reason"
  else
    echo "$BARE" | sed 's/^/    /'
    bad "1+ #[ignore] without a reason (use #[ignore = \"why\"])"
  fi
else
  tail -40 /tmp/verify_rust_tests.log
  bad "Rust tests failed (see /tmp/verify_rust_tests.log)"
fi

# ── Collect background jobs ─────────────────────────────────────────────────
note "frontend"
wait "$FRONTEND_LINT_PID"
if [ $? -eq 0 ]; then
  ok "eslint"
else
  tail -20 /tmp/verify_frontend_lint.log 2>/dev/null || true
  bad "frontend lint failed (see /tmp/verify_frontend_lint.log)"
fi
wait "$FRONTEND_TYPE_PID"
if [ $? -eq 0 ]; then
  ok "tsc --noEmit"
else
  tail -20 /tmp/verify_frontend_type.log 2>/dev/null || true
  bad "frontend type-check failed (see /tmp/verify_frontend_type.log)"
fi
wait "$FRONTEND_TEST_PID"
if [ $? -eq 0 ]; then
  ok "vitest"
else
  tail -20 /tmp/verify_frontend_test.log 2>/dev/null || true
  bad "frontend vitest failed (see /tmp/verify_frontend_test.log)"
fi

note "eBPF programs"
if (cd bpftools && make test > /tmp/verify_bpftools.log 2>&1); then
  ok "make -C bpftools test"
else
  tail -30 /tmp/verify_bpftools.log
  bad "make -C bpftools test failed"
fi

# ── Data and wire contracts ─────────────────────────────────────────────────
note "wire corpus + baseline integrity"
if python3 scripts/wire/check_baselines.py; then
  ok "wire fixtures, FPR baseline and overhead baseline are internally consistent"
else
  bad "baseline gate failed (run with no arguments for details)"
fi

if python3 scripts/check_ts_contract.py > /tmp/verify_ts_contract.log 2>&1; then
  ok "Rust↔TS wire contract (enums + required fields)"
else
  bad "Rust↔TS wire contract drift (see /tmp/verify_ts_contract.log)"
fi

note "compact_db preserves identity contract"
COMPACT_OUT=$( (cd env/scripts && python3 -m unittest test_compact_db 2>&1) )
if [ $? -eq 0 ]; then
  ok "v1 table and v2 beliefs/views survive compaction; header is preserved"
else
  printf '%s\n' "$COMPACT_OUT" | tail -20
  bad "compact_db drops the identity contract (run: cd env/scripts && python3 -m unittest test_compact_db -v)"
fi

note "audit budget (offline)"
if AUDIT_OUT=$(python3 scripts/audit_deps.py --check-budget 2>&1); then
  printf '%s\n' "$AUDIT_OUT" | sed 's/^/  /'
  ok "audit budget is structurally valid (run network audits separately before release)"
else
  printf '%s\n' "$AUDIT_OUT"
  bad "scripts/audit-budget.json is invalid — see scripts/audit_deps.py"
fi
AUDIT_TESTS=$("$PYTHON" -m unittest discover -s scripts/tests -p 'test_audit_deps.py' 2>&1)
AUDIT_RC=$?
AUDIT_RAN=$(printf '%s\n' "$AUDIT_TESTS" | sed -n 's/^Ran \([0-9]\+\) tests\?.*/\1/p' | tail -1)
if [ ! -f scripts/tests/test_audit_deps.py ]; then
  bad "scripts/tests/test_audit_deps.py is missing"
elif [ "$AUDIT_RC" -eq 0 ] && [ "${AUDIT_RAN:-0}" -ge 24 ]; then
  ok "audit gate decision rules hold (${AUDIT_RAN} contract tests)"
else
  printf '%s\n' "$AUDIT_TESTS" | tail -20
  bad "audit gate contract tests failed or ran fewer than 24 (ran=${AUDIT_RAN:-0}, rc=$AUDIT_RC)"
fi

# ── Structural contracts (fast, no external deps) ───────────────────────────
#
# These guard properties that nothing else in this gate covers, and each is under
# two seconds. They were previously opt-in research tests, so a broken docs link and
# a corpus walker that counted `archive/` copies both survived a green gate (§144).
note "structural contracts"
STRUCTURAL_TESTS=(
  compare/tests/test_docs_links.py
  scripts/tests/test_corpus_walkers_respect_exclusions.py
  scripts/tests/test_scenario_inventory.py
  scripts/tests/test_g4_doc_numbers_consistent.py
  scripts/tests/test_adr_0033_consistency.py
  scripts/tests/test_adr_0034_consistency.py
  scripts/tests/test_adr_0043_consistency.py
  scripts/tests/test_adr_0044_consistency.py
  scripts/tests/test_adr_0045_consistency.py
  scripts/tests/test_adr_0046_consistency.py
  scripts/tests/test_adr_0047_consistency.py
  scripts/tests/test_adr_0048_consistency.py
  scripts/tests/test_adr_0049_consistency.py
  scripts/tests/test_adr_0050_consistency.py
  scripts/tests/test_adr_0051_consistency.py
  scripts/tests/test_adr_0052_consistency.py
  scripts/tests/test_adr_0053_consistency.py
  scripts/tests/test_adr_0054_consistency.py
  scripts/tests/test_gt_consistency_audit.py
  scripts/tests/test_adr_0055_consistency.py
  scripts/tests/test_adr_0056_consistency.py
  scripts/tests/test_adr_0057_consistency.py
  scripts/tests/test_adr_0058_consistency.py
  scripts/tests/test_adr_0059_consistency.py
  scripts/tests/test_adr_0060_consistency.py
  scripts/tests/test_adr_0061_consistency.py
  scripts/tests/test_adr_0062_consistency.py
  scripts/tests/test_adr_0063_consistency.py
  scripts/tests/test_adr_0064_consistency.py
  scripts/tests/test_confidence_discrimination_audit.py
  scripts/tests/test_detection_baseline_audit.py
  scripts/tests/test_feature_ceiling_audit.py
  scripts/tests/test_adr_0069_consistency.py
  scripts/tests/test_adr_0070_consistency.py
  scripts/tests/test_adr_0071_consistency.py
  scripts/tests/test_adr_0072_consistency.py
  scripts/tests/test_boundary_evidence_audit.py
  scripts/tests/test_evidence_availability_audit.py
  scripts/tests/test_adr_0075_consistency.py
  scripts/tests/test_adr_0076_consistency.py
  scripts/tests/test_adr_0077_consistency.py
  scripts/tests/test_adr_0078_consistency.py
  scripts/tests/test_adr_0079_consistency.py
  scripts/tests/test_adr_0080_consistency.py
  scripts/tests/test_adr_0081_consistency.py
  scripts/tests/test_adr_0082_consistency.py
  scripts/tests/test_alert_sort_consistency.py
  scripts/tests/test_adr_0083_consistency.py
  scripts/tests/test_adr_0084_consistency.py
  scripts/tests/test_adr_0085_consistency.py
  scripts/tests/test_adr_0086_consistency.py
  scripts/tests/test_adr_0087_consistency.py
  scripts/tests/test_adr_0088_consistency.py
  scripts/tests/test_adr_0089_consistency.py
  scripts/tests/test_adr_0090_consistency.py
  scripts/tests/test_adr_0091_consistency.py
  scripts/tests/test_adr_0092_consistency.py
  scripts/tests/test_adr_0093_consistency.py
  scripts/tests/test_adr_0094_consistency.py
  scripts/tests/test_adr_0095_consistency.py
  scripts/tests/test_adr_0096_consistency.py
  scripts/tests/test_adr_0097_consistency.py
  scripts/tests/test_adr_0098_consistency.py
  scripts/tests/test_adr_0099_consistency.py
  scripts/tests/test_adr_0100_consistency.py
  scripts/tests/test_adr_0101_consistency.py
  scripts/tests/test_adr_0102_consistency.py
  scripts/tests/test_adr_0103_consistency.py
  scripts/tests/test_adr_0104_consistency.py
  scripts/tests/test_adr_0105_consistency.py
  scripts/tests/test_adr_0106_consistency.py
  scripts/tests/test_adr_0107_consistency.py
  scripts/tests/test_adr_0108_consistency.py
  scripts/tests/test_adr_0109_consistency.py
  scripts/tests/test_adr_0110_consistency.py
  scripts/tests/test_g3_live_batch_ablation.py
  compare/tests/test_carrier_vocabulary.py
  scripts/tests/test_capabilities_runnability_gap.py
  scripts/tests/test_evaluation_importability.py
)
if STRUCTURAL_OUT=$("$PYTHON" -m pytest -q "${STRUCTURAL_TESTS[@]}" 2>&1); then
  STRUCTURAL_RAN=$(printf '%s\n' "$STRUCTURAL_OUT" | sed -n 's/^\([0-9]\+\) passed.*/\1/p' | tail -1)
  ok "docs links resolve; corpus walkers skip retired copies; ADR facts pinned (${STRUCTURAL_RAN:-0} tests)"
else
  printf '%s\n' "$STRUCTURAL_OUT" | tail -30
  bad "structural contract tests failed — see output above"
fi

# ── Research: evidence-bounded WAM reference contract ───────────────────────
# `research/wam_reference` is an executable contract, not a production scorer:
# it rejects unique-attribution claims the evidence cannot support. A missing
# file must fail here rather than silently skipping the contract.
note "research gate  evidence-bounded WAM reference"
if [ ! -s research/wam_reference/model.py ] || [ ! -s research/wam_reference/tests/test_model.py ]; then
  bad "evidence-bounded WAM reference source or regression tests missing"
else
  WAM_OUT=$("$PYTHON" -m unittest discover -s research/wam_reference/tests -p 'test_*.py' 2>&1)
  WAM_RC=$?
  printf '%s\n' "$WAM_OUT" > /tmp/verify_wam_reference.log
  WAM_RAN=$(printf '%s\n' "$WAM_OUT" | sed -nE 's/^Ran ([0-9]+) tests? in .*/\1/p' | tail -1)
  if [ "$WAM_RC" -eq 0 ] && [ "${WAM_RAN:-0}" -ge 25 ]; then
    ok "evidence-bounded WAM contracts: ${WAM_RAN} tests"
  else
    bad "evidence-bounded WAM gate failed or silently skipped (ran=${WAM_RAN:-0}, rc=$WAM_RC; see /tmp/verify_wam_reference.log)"
  fi
fi

note "verification boundary"
cat <<'EOF'
  · This gate does not establish detection efficacy, browser behavior or kernel loading.
  · Research/evidence suites: see scripts/README.md (opt-in; changes to compare/env/annotator/datasets).
  · Browser E2E: cd frontend && npm run test:e2e (requires the dev server and a browser).
  · Kernel loading, network dependency audits and scientific experiments require separate recorded verification.
EOF

if [ "$FAILED" -eq 0 ]; then
  printf '\n\033[32m══ verify: all gates passed ══\033[0m\n'
else
  printf '\n\033[31m══ verify: FAILED ══\033[0m\n'
fi
exit "$FAILED"
