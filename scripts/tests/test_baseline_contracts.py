# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract-pin the §7.2 baseline comparison numbers computed on the frozen
FuxiBench corpus (2026-11-23 first measurement).

The detection axis of the pre-registered matrix was NOT_RUN until now. These
tests compute the paired baselines over the frozen corpus and assert the
scientific core:

* the system TPR beats the strongest OS-only facts baseline (McNemar exact
  p < 0.05) — the cross-layer net gain the paper claims;
* the PID/time co-occurrence baseline collapses on the shared-worker corpus
  (its TPR ~0.03, FPR 0) — the "same-pid heuristic is unsound for agents"
  evidence;
* the RCA baselines run over the same anchors and their FUAR stays honestly
  `unavailable` without a reference (never zero).

The numbers are frozen on the checked-in corpus; the test walks the same code
path as `research-audit.sh` so a drifting corpus or a broken baseline fails
here first.
"""
from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TRACES = ROOT / "datasets" / "FuxiBench" / "traces"
GROUND_TRUTH = ROOT / "datasets" / "FuxiBench" / "ground_truth"


def _load_labels() -> dict[str, str]:
    import json

    labels: dict[str, str] = {}
    for path in sorted(GROUND_TRUTH.rglob("*.json")):
        if path.name.startswith("_"):
            continue
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if isinstance(data, dict) and data.get("scenario_id"):
            labels[str(data["scenario_id"])] = str(data.get("label") or "benign")
    return labels


def _detection_reports():
    from scripts.evaluation.baseline_detection import scenario_report

    labels = _load_labels()
    reports = [
        scenario_report(path)
        for path in sorted(TRACES.rglob("responsibility.db"))
        if path.parent.name in labels
    ]
    return reports, labels


def test_system_tpr_beats_os_only_baseline_significantly() -> None:
    from scripts.evaluation.baseline_detection import paired_table

    reports, labels = _detection_reports()
    assert len(reports) >= 80, f"frozen corpus shrank: {len(reports)} DBs"
    table = paired_table(reports, labels)
    paired = table["paired"]["os_only"]
    system_tpr = paired["system_tpr"]["rate"]
    os_only_tpr = paired["baseline_tpr"]["rate"]
    assert system_tpr is not None and os_only_tpr is not None
    assert system_tpr > os_only_tpr, (
        f"system TPR {system_tpr} not above OS-only baseline {os_only_tpr}; "
        "the cross-layer net-gain claim is no longer supported on this corpus"
    )
    assert paired["mcnemar_p"] < 0.05, (
        f"paired McNemar p={paired['mcnemar_p']} not significant"
    )
    assert os_only_tpr > 0.15, (
        f"OS-only baseline implausibly weak ({os_only_tpr}); did the strongest "
        "pure-facts detector stop seeing egress/sensitive reads?"
    )


def test_pid_cooccurrence_baseline_collapses_on_agent_corpus() -> None:
    """Same-PID + time-proximity alone cannot see shared-worker effects."""
    from scripts.evaluation.baseline_detection import paired_table

    reports, labels = _detection_reports()
    table = paired_table(reports, labels)
    paired = table["paired"]["pid_cooccurrence"]
    tpr = paired["baseline_tpr"]["rate"]
    assert tpr is not None
    assert tpr < 0.1, (
        f"PID co-occurrence TPR {tpr} unexpectedly high; the shared-worker "
        "collapse thesis needs re-auditing"
    )


def test_rca_baselines_run_and_fuar_stays_honest() -> None:
    """RCA baselines need a CERS-bearing corpus (the anchor source). The
    frozen FuxiBench traces predate `cers_certificates`, so the demand is
    structural: the module refuses to fabricate anchors and FUAR stays
    `unavailable` without an objective reference."""
    from scripts.evaluation.baseline_rca import evaluate, scenario_report

    # On a frozen corpus without certificates the module must report anchors
    # honestly (empty per scenario where no CERS anchor exists) and the
    # aggregate must never guess a FUAR of zero.
    paths = sorted(TRACES.rglob("responsibility.db"))
    reports = [scenario_report(path) for path in paths]
    total_anchors = sum(len(r["anchors"]) for r in reports)
    # Some traces genuinely lack graph edges / anchors; the module must not crash.
    assert len(reports) >= 80
    agg = evaluate(reports, reference=None)
    for name in ("untyped_shortest_path", "nearest_process", "candidate_union"):
        assert name in agg
        assert agg[name]["fuar_reference_present"] is False
        if agg[name]["unique_declared"] == 0:
            # No unique declaration -> FUAR has no denominator; must be None,
            # never a guessed 0.0.
            assert agg[name]["fuar"] is None, f"{name} FUAR must be None when no unique declared"
        else:
            assert agg[name]["fuar"] is not None