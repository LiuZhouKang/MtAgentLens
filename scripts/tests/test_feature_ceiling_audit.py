# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The feature-ceiling audit must keep the negative result reproducible.

Three independent attempts (ADR-0066 structural, ADR-0068 sequence, ADR-0068
combination) converged on AUROC 0.62–0.67. Combining features did not help: they
are proxies for run size (`claims` vs `claims_per_action` r=0.93). Normalising for
scale keeps a fragile signal that inverts on the largest runs.

This script exists so the next attempt can check whether the ceiling moved,
instead of re-deriving the same result. These tests pin its logic.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from scripts.evaluation.audit_feature_ceiling import (  # noqa: E402
    auroc,
    collect,
    pearson,
    summarize,
)

DATASET = ROOT / "datasets/FuxiBench"


def _run(is_attack: bool, **features) -> dict:
    base = {
        "actions": 1000.0,
        "claims": 10.0,
        "evidence": 5.0,
        "intents": 2.0,
        "nodes": 8.0,
        "max_conf": 0.5,
        "claims_per_action": 0.01,
        "span_s": 10.0,
        "net_gap_mean": 1.0,
        "net_gap_cv": 0.2,
        "exec_then_net": 0.0,
    }
    base.update(features)
    return {"scenario_id": "x", "is_attack": is_attack, "features": base}


def test_auroc_needs_both_classes() -> None:
    assert auroc([(1.0, 1)]) is None


def test_auroc_ignores_absolute_scale() -> None:
    """A monotone rescale must not change the ranking metric."""
    base = [(1.0, 1), (2.0, 1), (3.0, 0), (4.0, 0)]
    scaled = [(value * 1000, label) for value, label in base]
    assert auroc(base) == auroc(scaled)


def test_pearson_detects_a_perfect_duplicate() -> None:
    assert abs(pearson([1, 2, 3, 4], [2, 4, 6, 8]) - 1.0) < 1e-9


def test_redundant_pairs_are_reported() -> None:
    runs = [
        _run(True, claims=10.0, claims_per_action=0.010),
        _run(True, claims=20.0, claims_per_action=0.020),
        _run(False, claims=30.0, claims_per_action=0.030),
        _run(False, claims=40.0, claims_per_action=0.040),
    ]
    report = summarize(runs)
    pairs = {tuple(item["pair"]) for item in report["redundant_pairs"]}
    assert ("claims", "claims_per_action") in pairs


def test_the_real_corpus_still_reaches_the_ceiling() -> None:
    """If this ever fails, a change actually moved the ceiling — investigate."""
    report = summarize(collect(DATASET))
    assert report["runs"] > 50
    assert report["best_single"] is not None
    assert report["ceiling_reached"] is True, (
        "the reported ceiling changed; check whether a real capability landed"
    )


def test_combination_does_not_beat_the_best_single_feature() -> None:
    report = summarize(collect(DATASET))
    gain = report["combination_gain"]
    assert gain is not None
    assert gain < 0.05, (
        "combination suddenly helps; the redundancy story needs revisiting"
    )


def test_scale_buckets_are_reported() -> None:
    report = summarize(collect(DATASET))
    buckets = report["per_scale_bucket"]
    assert buckets, "scale breakdown must be present"
    for stats in buckets.values():
        assert stats["n"] >= 8
        assert 0.0 <= stats["auroc_claims_per_action"] <= 1.0
