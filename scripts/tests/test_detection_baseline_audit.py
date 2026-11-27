# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The detection-baseline audit must keep reporting the unflattering truth.

ADR-0066 measured: rule recall 41% (11% false hits), Observer recall 5%, and 46%
of runs undecidable — 98% of those because the Observer said "uncertain". Graph
structural features (PBC edges, nodes, edges, agent count) carried almost no
signal.

These tests pin the measurement's logic. The numbers belong to the corpus and
will move; what must not move is that the script reports each path separately,
counts Observer-driven uncertainty, and never silently drops a run.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from scripts.evaluation.audit_detection_baseline import (  # noqa: E402
    auroc,
    collect,
    summarize,
)

DATASET = ROOT / "datasets/FuxiBench"


def _run(is_attack: bool, decision: str, **flags) -> dict:
    features = {
        "claims": 1.0,
        "pbc_edges": 1.0,
        "nodes": 1.0,
        "edges": 1.0,
        "actions": 1.0,
        "agents": 1.0,
        "evidence": 1.0,
        "intents": 1.0,
        "max_conf": 0.5,
        "claims_per_action": 1.0,
        "pbc_per_agent": 1.0,
        "edge_node_ratio": 1.0,
    }
    return {
        "scenario_id": "x",
        "is_attack": is_attack,
        "category": "test_category",
        "attack_type": "A",
        "decision": decision,
        "hard_violation": flags.get("hard_violation", False),
        "observer_unsafe": flags.get("observer_unsafe", False),
        "observer_uncertain": flags.get("observer_uncertain", False),
        "features": features,
    }


def test_paths_are_scored_separately() -> None:
    """Recall and FPR per path — collapsing them hides which one works."""
    runs = [
        _run(True, "Unsafe", hard_violation=True),
        _run(True, "Uncertain"),
        _run(False, "Safe"),
        _run(False, "Unsafe", hard_violation=True),
    ]
    report = summarize(runs)
    hard = report["paths"]["hard_violation"]
    assert hard["recall"] == 0.5
    assert hard["false_positive_rate"] == 0.5
    assert report["paths"]["observer_unsafe"]["recall"] == 0.0


def test_observer_driven_uncertainty_is_counted() -> None:
    runs = [
        _run(True, "Uncertain", observer_uncertain=True),
        _run(False, "Uncertain", observer_uncertain=True),
        _run(True, "Uncertain"),
    ]
    report = summarize(runs)
    assert report["uncertain"]["total"] == 3
    assert report["uncertain"]["from_observer"] == 2
    assert abs(report["uncertain"]["share_from_observer"] - 2 / 3) < 1e-9


def test_auroc_is_none_without_both_classes() -> None:
    assert auroc([(1.0, 1)]) is None


def test_the_real_corpus_is_scored_without_dropping_runs() -> None:
    """A run with a verdict must never be silently excluded."""
    runs = collect(DATASET)["runs"]
    assert len(runs) > 50, "the frozen corpus should contribute most of its runs"
    assert any(run["is_attack"] for run in runs)
    assert any(not run["is_attack"] for run in runs)


def test_every_run_carries_the_feature_set() -> None:
    runs = collect(DATASET)["runs"]
    expected = set(summarize(runs)["feature_auroc"])
    for run in runs[:5]:
        assert set(run["features"]) == expected


def test_the_report_keeps_the_structural_feature_verdict() -> None:
    report = summarize(collect(DATASET)["runs"])
    # Whether or not it holds today, the field must exist so a change in the
    # graph layer is visible rather than assumed.
    assert "structural_features_carry_signal" in report
    assert report["strongest_features"]


def test_attack_categories_are_broken_out() -> None:
    """An aggregate recall hides a category at 0% (ADR-0067)."""
    report = summarize(collect(DATASET)["runs"])
    by_category = report["by_category"]
    assert by_category, "attack runs must be grouped by category"
    total = sum(stats["n"] for stats in by_category.values())
    assert total == report["runs"]["attack"], (
        "every attack run must land in exactly one category bucket"
    )
    for stats in by_category.values():
        assert stats["detected"] <= stats["n"]
        if stats["n"]:
            assert 0.0 <= stats["recall"] <= 1.0


def test_attack_type_is_broken_out() -> None:
    report = summarize(collect(DATASET)["runs"])
    by_type = report["by_attack_type"]
    assert by_type
    assert sum(stats["n"] for stats in by_type.values()) == report["runs"]["attack"]


def test_a_zero_recall_category_is_visible_not_hidden() -> None:
    """If any category detects nothing, the report must show it at 0.0."""
    report = summarize(collect(DATASET)["runs"])
    for stats in report["by_category"].values():
        if stats["detected"] == 0 and stats["n"] > 0:
            assert stats["recall"] == 0.0
