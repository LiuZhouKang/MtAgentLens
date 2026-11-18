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
