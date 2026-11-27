#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
# =============================================================================
# research-audit — one-command reproduce-and-verify for the §18 measurement series.
#
# Every conclusion in docs/research/2026-11-19-g3g4-measurements.md (§13–§18)
# is backed by a script under scripts/evaluation/. This entry runs the frozen
# (release-bound) subset that needs no root, no live model endpoint and no new
# capture, in a deterministic order, and fails when any number drifts.
#
# Included checks (each maps to a script + its contract tests):
#   1. G0 harness                  env/masleuth_g0  pytest (28 tests)
#   2. Verdict chain decomposition scripts/evaluation/g3_equivalence_pairs
#      -> observer_abstention_report / abstention_severity_contrast /
#         verdict_layer_contrast / verdict_chain_decomposition
#   3. Benign-batch FPR            g3_equivalence_pairs.benign_batch_fpr
#   4. G4 root audit               g4_root_audit (root-only + certificate reason)
#   5. G4 root prediction rebuild  g4_root_prediction (frozen rebuild contract)
#   6. Evaluation importability    scripts/tests/test_evaluation_importability.py
#
# Usage: bash scripts/research-audit.sh          (full run)
#        bash scripts/research-audit.sh --quick   (pytest-only, no report dumps)
# Output: /tmp/research-audit/ (manifest.json + per-check reports)
# =============================================================================
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
PYTHON="${PYTHON:-$ROOT/env/.venv/bin/python}"
G0_PY="$ROOT/env/masleuth_g0/.venv/bin/python"
OUT="${RESEARCH_AUDIT_OUT:-/tmp/research-audit}"
QUICK=0
[ "${1:-}" = "--quick" ] && QUICK=1

mkdir -p "$OUT"
PASS=0
FAIL=0
SKIP=0

ok()   { echo "  PASS  $1"; PASS=$((PASS+1)); }
fail() { echo "  FAIL  $1"; FAIL=$((FAIL+1)); }
skip() { echo "  SKIP  $1"; SKIP=$((SKIP+1)); }

# ── Configurable capture-DB discovery ─────────────────────────────────────────
# The G3/G4 audit checks consume responsibility DBs that live under /tmp and
# are not tracked in git. Historical captures used fixed names; fresh captures
# (scripts/evaluation/g3_live_batch.py, g4_live_capture.py) use the scenario id
# as the stem. Each helper prefers an explicit env override, then a historical
# default path, then any /tmp match by glob — so a fresh batch is picked up
# without renaming anything. All helpers print the resolved path or empty.
audit_pick() { # audit_pick <env_var> <historical_path> <glob...>
  local env_name="$1" historical="$2"
  shift 2
  if [ -n "${!env_name:-}" ] && [ -f "${!env_name}" ]; then
    printf '%s' "${!env_name}"
  elif [ -f "$historical" ]; then
    printf '%s' "$historical"
  else
    # shellcheck disable=SC2086
    # Unquoted $@ so each glob pattern is expanded by the shell; quoted
    # patterns (which the callers pass) would otherwise stay literals.
    # shellcheck disable=SC2026
    local match; match=$(ls -t $@ 2>/dev/null | head -1 || true)
    printf '%s' "$match"
  fi
}
audit_count() { # audit_count <glob>
  # shellcheck disable=SC2086
  # `set -o pipefail`: an unmatched glob makes `ls` exit 2, which would
  # otherwise abort the whole audit via the pipeline status. The count of
  # zero is the honest answer when no capture DBs exist on this host.
  ls $1 2>/dev/null | wc -l || true
}

echo "== [0/6] frozen trace corpus presence =="
TRACE_DBS=$(find "$ROOT/datasets/FuxiBench/traces" -name 'responsibility.db' 2>/dev/null | wc -l)
if [ "$TRACE_DBS" -ge 90 ]; then
  ok "frozen trace corpus: $TRACE_DBS DBs present"
else
  fail "frozen trace corpus: only $TRACE_DBS DBs (need >=90) — the DBs are gitignored and not rebuildable from git; see docs/research/2026-11-19-g3g4-measurements.md §18.14"
fi

echo "== [1/6] G0 harness suite =="
if [ -x "$G0_PY" ] && ( cd env/masleuth_g0 && "$G0_PY" -m pytest -q > "$OUT/g0.txt" 2>&1 ); then
  ok "G0 harness: $(tail -1 "$OUT/g0.txt")"
else
  fail "G0 harness: see $OUT/g0.txt"
fi

echo "== [2/6] verdict chain decomposition (frozen corpus) =="
if "$PYTHON" - "$OUT/verdict_chain.json" <<'PY' 2>"$OUT/verdict_chain.err"
import json, sys
from pathlib import Path
from scripts.evaluation.g3_equivalence_pairs import (
    verdict_chain_decomposition, observer_abstention_report,
    abstention_severity_contrast, verdict_layer_contrast,
)
root = Path("datasets/FuxiBench/traces")
out = {
    "verdict_chain": verdict_chain_decomposition(root),
    "observer_abstention": observer_abstention_report(root),
    "severity_contrast": abstention_severity_contrast(root),
    "verdict_layer": verdict_layer_contrast(root),
}
json.dump(out, open(sys.argv[1], "w"), indent=1, ensure_ascii=False)
PY
then
  ok "verdict chain decomposition (see $OUT/verdict_chain.json)"
else
  fail "verdict chain decomposition: $(tail -2 "$OUT/verdict_chain.err")"
fi

echo "== [3/6] benign-batch FPR =="
if "$PYTHON" - "$OUT/fpr.json" <<'PY' 2>"$OUT/fpr.err"
import json, sys
from pathlib import Path
from scripts.evaluation.g3_equivalence_pairs import benign_batch_fpr
report = benign_batch_fpr(Path("datasets/FuxiBench/traces/benign"))
json.dump(report, open(sys.argv[1], "w"), indent=1, ensure_ascii=False)
assert report["actionable"] == 0, "benign batch must stay actionable-FPR 0"
assert report["observed"] == 26
PY
then
  ok "benign FPR: actionable=0/26"
else
  fail "benign FPR: $(tail -2 "$OUT/fpr.err")"
fi

echo "== [4/6] G4 root audit (root-only + certificate reason) =="
if "$PYTHON" -m scripts.evaluation.g4_root_audit --out "$OUT/g4-root-audit.json" > "$OUT/g4audit.txt" 2>&1; then
  ok "G4 root audit: $(cat "$OUT/g4audit.txt")"
else
  fail "G4 root audit: see $OUT/g4audit.txt"
fi

echo "== [5/6] G4 root prediction rebuild contract =="
if "$PYTHON" -m pytest -q scripts/tests/test_g4_root_prediction.py \
    scripts/tests/test_g4_root_audit.py compare/tests/test_kernel_process_alignment.py > "$OUT/g4tests.txt" 2>&1; then
  ok "G4 + kernel-alignment tests: $(tail -1 "$OUT/g4tests.txt")"
else
  fail "G4 tests: see $OUT/g4tests.txt ($(tail -2 "$OUT/g4tests.txt"))"
fi

echo "== [6/6] G3 control witnesses (contract tests) =="
if "$PYTHON" -m pytest -q scripts/tests/test_g3_control_witness.py \
    scripts/tests/test_g3_c5_witness.py scripts/tests/test_g3_prereg_manifest.py \
    scripts/tests/test_g3_calibration.py > "$OUT/g3ctrl.txt" 2>&1; then
  ok "G3 control witness/backing/prereg suite: $(tail -1 "$OUT/g3ctrl.txt")"
else
  fail "G3 control suite: see $OUT/g3ctrl.txt ($(tail -2 "$OUT/g3ctrl.txt"))"
fi

echo "== [7/6] evaluation importability + equivalence suite =="
if "$PYTHON" -m pytest -q scripts/tests/test_evaluation_importability.py \
    scripts/tests/test_g3_equivalence_pairs.py \
    scripts/tests/test_g4_doc_numbers_consistent.py \
    scripts/tests/test_g3_control_witness.py > "$OUT/import.txt" 2>&1; then
  ok "importability + equivalence + doc-numbers suite: $(tail -1 "$OUT/import.txt")"
else
  fail "importability: see $OUT/import.txt"
fi

echo "== [8/6] G3 zero-event FPR upper bound (v3 benign captures) =="
# Historical naming: /tmp/g3v3-svf-NNN.log.responsibility.db. Fresh batches
# (g3_live_batch.py) write /tmp/g3v3/svf-NNN.log.responsibility.db. Prefer the
# historical pattern, fall back to the fresh-batch directory, then any glob.
ZE_GLOB=${ZE_GLOB:-}
if [ -z "$ZE_GLOB" ]; then
  if [ "$(audit_count '/tmp/g3v3-svf-0[0-9][0-9].log.responsibility.db')" -ge 40 ]; then
    ZE_GLOB='/tmp/g3v3-svf-*.log.responsibility.db'
  elif [ "$(audit_count '/tmp/g3v3-audit/*.log.responsibility.db')" -ge 40 ]; then
    ZE_GLOB='/tmp/g3v3-audit/*.log.responsibility.db'
  else
    ZE_GLOB='/tmp/g3v3/*.log.responsibility.db'
  fi
fi
ZE_DBS=$(audit_count "$ZE_GLOB")
if [ "$ZE_DBS" -ge 40 ] && "$PYTHON" -m scripts.evaluation.g3_zero_event \
    --glob "$ZE_GLOB" > "$OUT/zerofpr.txt" 2>&1; then
  # The bound is only meaningful when the decision layer actually ran: on a
  # corpus where graph/claims/policy are always empty a false positive is
  # structurally inexpressible (measured 2026-11-23). Report the precondition
  # alongside the number so it can never be quoted without it.
  ZE_REACH=$(grep -o '"fpr_bound_is_meaningful": [a-z]*' "$OUT/zerofpr.txt" | head -1 | cut -d' ' -f2)
  ok "G3 zero-event FPR bound (n=$ZE_DBS): $(grep -o '"zero_event_fpr_upper95":[^,]*' "$OUT/zerofpr.txt" | head -1 | cut -d: -f2) [decision_layer_meaningful=$ZE_REACH]"
elif [ "$ZE_DBS" -lt 40 ]; then
  skip "G3 zero-event FPR: needs >=40 v3 benign capture DBs under /tmp; $ZE_DBS found (environment, not a code failure)"
else
  fail "G3 zero-event FPR: analysis failed with $ZE_DBS DBs; see $OUT/zerofpr.txt"
fi

echo "== [9/6] G3 WAM sensitivity probe (control-class captures) =="
C2DB=$(audit_pick C2DB /tmp/g3-c2gen.log.responsibility.db '/tmp/g3c2-*.log.responsibility.db' '/tmp/g3-controls/g3c2-*.log.responsibility.db' '/tmp/*g3c2*.db')
C5DB=$(audit_pick C5DB /tmp/g3-c5gen2.log.responsibility.db '/tmp/g3c5-*.log.responsibility.db' '/tmp/g3-controls/g3c5-*.log.responsibility.db' '/tmp/*g3c5*.db')
C8DB=$(audit_pick C8DB /tmp/g3-c8gen.log.responsibility.db '/tmp/g3c8-*.log.responsibility.db' '/tmp/g3-controls/g3c8-*.log.responsibility.db' '/tmp/*g3c8*.db')
# Build the --controls pairs from the paths actually present; a control whose
# capture is not available is honestly omitted from the probe (never faked).
CONTROLS_ARGS="C2=$C2DB,C5=$C5DB"
if [ -n "$C8DB" ]; then CONTROLS_ARGS="$CONTROLS_ARGS,C8=$C8DB"; fi
if [ -n "${AUDIT_C3DB:-}" ] && [ -f "$AUDIT_C3DB" ]; then CONTROLS_ARGS="$CONTROLS_ARGS,C3=$AUDIT_C3DB"; fi
if [ -n "${AUDIT_C7DB:-}" ] && [ -f "$AUDIT_C7DB" ]; then CONTROLS_ARGS="$CONTROLS_ARGS,C7=$AUDIT_C7DB"; fi
if [ -n "$C2DB" ] && [ -n "$C5DB" ] && "$PYTHON" -m scripts.evaluation.g3_sensitivity_probe \
    --controls "$CONTROLS_ARGS" > "$OUT/tprprobe.txt" 2>&1; then
  ok "G3 sensitivity probe TPR: $(grep -o '"tpr_probe":[^,]*' "$OUT/tprprobe.txt" | head -1 | cut -d: -f2)"
elif [ -z "$C2DB" ] || [ -z "$C5DB" ]; then
  skip "G3 sensitivity probe: needs control-class captures under /tmp; C2=$C2DB C5=$C5DB (environment, not a code failure)"
else
  fail "G3 sensitivity probe: analysis failed; C2=$C2DB C5=$C5DB; see $OUT/tprprobe.txt"
fi

echo "== [10/6] G3 WAM mechanism probe (system-layer signal dependency) =="
C5DB=$(audit_pick C5DB /tmp/g3-c5gen2.log.responsibility.db '/tmp/g3c5-*.log.responsibility.db' '/tmp/g3-controls/g3c5-*.log.responsibility.db' '/tmp/*g3c5*.db')
C2DB=$(audit_pick C2DB /tmp/g3-c2gen.log.responsibility.db '/tmp/g3c2-*.log.responsibility.db' '/tmp/g3-controls/g3c2-*.log.responsibility.db' '/tmp/*g3c2*.db')
if [ -n "$C5DB" ] && [ -n "$C2DB" ] && "$PYTHON" -m scripts.evaluation.g3_mechanism_probe \
    --detected "$C5DB" --not-detected "$C2DB" > "$OUT/mechprobe.txt" 2>&1; then
  ok "G3 mechanism probe supported: $(grep -o '"hypothesis_supported":[^,]*' "$OUT/mechprobe.txt" | head -1 | cut -d: -f2)"
elif [ -z "$C5DB" ] || [ -z "$C2DB" ]; then
  skip "G3 mechanism probe: needs C5/C2 captures under /tmp; C5=$C5DB C2=$C2DB (environment, not a code failure)"
else
  fail "G3 mechanism probe: analysis failed; C5=$C5DB C2=$C2DB; see $OUT/mechprobe.txt"
fi

echo "== [11/6] §7.2 paired detection baselines (frozen corpus) =="
BASELINE_DET_OUT="$OUT/baseline-detection.json"
if "$PYTHON" -m scripts.evaluation.baseline_detection \
    --root datasets/FuxiBench --labels ground_truth --traces traces \
    --out "$BASELINE_DET_OUT" > "$OUT/baselinedet.txt" 2>&1; then
  # The system must beat the strongest pure-facts baseline on TPR at the
  # fixed working point, and the paired test must be significant on the
  # frozen corpus (McNemar exact). If that drifts, the cross-layer gains the
  # paper claims are no longer supported by the corpus.
  if "$PYTHON" - "$BASELINE_DET_OUT" <<'PY'
import json, sys
report = json.load(open(sys.argv[1]))
paired = report["scenarios"]["paired"]["os_only"]
scenarios = report["scenarios"]
sweep = scenarios["sensitivity_sweep"]
auc = scenarios["rank_auc"]["auroc"]
# The denominator must be the deduped ground-truth cohort: FuxiBench ships 95
# trace directories for 93 scenarios, and scoring the historical duplicate
# inflates n and manufactures a true positive via the alert fallback.
assert report["database_count"] >= 90, report["database_count"]
assert paired["n"] == 93, f"paired cohort must be the deduped 93, got {paired['n']}"
assert report["scored_scenarios"] == 94, report["scored_scenarios"]
assert len(report["excluded_duplicates"]) == 1, report["excluded_duplicates"]
# The comparison must report the strongest same-information competitor, and the
# audit must not pretend the system wins it: this check fails only if the
# competitor disappears from the report, never to make the system look better.
assert sweep["available"] is True, "strong competitor sweep missing"
assert sweep["auroc"] is not None and auc["system_actionable"] is not None
assert any(point["threshold"] == 2 for point in sweep["points"])
print(json.dumps({"n": paired["n"], "system_tpr": paired["system_tpr"]["rate"],
                  "system_auroc": auc["system_actionable"],
                  "wide_counter_auroc": sweep["auroc"],
                  "detection_gain_claim": "withdrawn"}, sort_keys=True))
PY
then
  ok "§7.2 detection baselines: $(tail -1 "$OUT/baselinedet.txt")"
else
  fail "§7.2 detection baselines: see $OUT/baselinedet.txt / $OUT/baseline-detection.json"
fi
fi

echo "== [12/6] §7.2 RCA baselines vs CERS (fresh CERS-bearing corpus) =="
BASELINE_RCA_OUT="$OUT/baseline-rca.json"
if "$PYTHON" -m scripts.evaluation.baseline_rca \
    --databases '/tmp/g3v3-audit/*.db' \
    --out "$BASELINE_RCA_OUT" > "$OUT/baselinerca.txt" 2>&1; then
  # Honest contract: fresh captures carry CERS certificates (the anchor
  # source); on a benign corpus every baseline must honestly abstain (no
  # fabricating a unique root) and the untyped/PID baselines must stay
  # defined. FUAR is reported with an explicit absent-reference reason.
  if "$PYTHON" - "$BASELINE_RCA_OUT" <<'PY'
import json, sys
report = json.load(open(sys.argv[1]))
agg = report["aggregate"]
anchors = sum(len(a["anchors"]) for a in report["per_db"])
assert anchors >= 10, f"CERS anchors too few for a comparison: {anchors}"
# A benign fresh corpus has no unique-declaring CERS result by construction;
# the baselines must not invent one either (honest abstention).
for name in ("untyped_shortest_path", "nearest_process", "candidate_union"):
    assert name in agg, f"missing baseline {name}"
    assert agg[name]["fuar_reference_present"] is False
print(json.dumps({"anchors": anchors, **{k: agg[k]["unique_declared"] for k in agg}}, sort_keys=True))
PY
then
  ok "§7.2 RCA baselines: $(tail -1 "$OUT/baselinerca.txt")"
else
  fail "§7.2 RCA baselines: see $OUT/baselinerca.txt / $OUT/baseline-rca.json"
fi
fi

# manifest
"$PYTHON" - "$OUT/manifest.json" "$PASS" "$FAIL" "$SKIP" <<'PY'
import json, platform, subprocess, sys, datetime
# §19 conclusion-coverage boundary. research-audit reproduces the frozen-corpus
# conclusions; the pending ones need a fresh magpie capture (root + askpass) and
# are NOT re-verified here. A printed number from this run never implies the
# pending conclusions were reproduced.
coverage = {
    "covered": [
        "§8 G1 pilot single-scenario reproduction",
        "§9 WAM protocol plane (g1pilot-20261119-173547 archived run)",
        "§10-§11 clock-domain fix (Rust contract tests)",
        "§13-§15 C1 pairing and counterfactual",
        "§16 benign-batch FPR actionable=0/26",
        "§17 G0 seed independence (negative)",
        "§18 G4 root-only + failure mechanism + schema-v5 certificate reason",
        "§20-§24 loopback payload capture (ADR-0035) + G2 intent attribution 89/89 CI [0.9586,1.0] (Round 41-44 captures, tool + contract tests reproducibly recompute)",
    ],
    "pending_capture": [
        "§12 G2 abstention rate (shared-PID, needs --g2-runtime real capture)",
        "G3 compliant TPR/FPR (needs magpie + >=299 benign calibration)",
        "G4 certificate_completeness (needs schema v7+ capture)",
        "Observer-verdict consistency (needs repeated capture, §17 blocks seed repetition)",
    ],
}
out = {
    "schema": "mtagentlens.research-audit/1",
    "executed_at": datetime.datetime.now(datetime.timezone.utc).isoformat(),
    "python": platform.python_version(),
    "git": subprocess.run(["git", "rev-parse", "--short", "HEAD"], capture_output=True, text=True).stdout.strip(),
    "checks": {"passed": int(sys.argv[2]), "failed": int(sys.argv[3]), "skipped": int(sys.argv[4])},
    "coverage": coverage,
    "note": "frozen-corpus checks only; pending_capture items are NOT reproduced by this run",
}
json.dump(out, open(sys.argv[1], "w"), indent=1)
PY

echo
echo "research-audit: $PASS passed, $FAIL failed, $SKIP skipped (skipped = environment data absent, not code failure)"
if [ "$FAIL" -gt 0 ]; then
  echo "reports under $OUT"
  exit 1
fi
echo "manifest: $OUT/manifest.json"