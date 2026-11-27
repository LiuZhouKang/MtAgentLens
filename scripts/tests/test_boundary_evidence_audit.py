# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The boundary-evidence audit must keep the category-spread finding reproducible.

ADR-0073 measured that boundary crossings recall 44.8% of attacks at a 22.9%
false-positive rate — and, decisively, that the rate varies from 0% to 91% across
attack categories. A verdict category built on that would catch one family
(`multi_agent_attack`) and miss four.

These tests pin the logic that produced that conclusion.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from scripts.evaluation.audit_boundary_evidence import (  # noqa: E402
    has_boundary_evidence,
    load_replays,
    summarize,
)

DATASET = ROOT / "datasets/FuxiBench"


def _run(verdict: str, *provenance: str, run_id: str = "r") -> dict:
    return {"run_id": run_id, "verdict": verdict, "provenance": list(provenance)}


def test_boundary_token_is_detected_in_provenance() -> None:
    assert has_boundary_evidence(_run("Uncertain", "observer_uncertain:x1", "boundary_evidence:42"))
    assert not has_boundary_evidence(_run("Uncertain", "observer_uncertain:x1"))


def test_recall_and_fpr_are_computed_separately() -> None:
    labels = {
        "a1": {"label": "attack", "category": "x"},
        "a2": {"label": "attack", "category": "x"},
        "b1": {"label": "benign", "category": "benign"},
        "b2": {"label": "benign", "category": "benign"},
    }
    run_to_sid = {"r1": "a1", "r2": "a2", "r3": "b1", "r4": "b2"}
    runs = [
        _run("Uncertain", "boundary_evidence:500", run_id="r1"),  # a1 hit
        _run("Uncertain", run_id="r2"),  # a2 miss
        _run("Uncertain", "boundary_evidence:200", run_id="r3"),  # b1 false positive
        _run("Uncertain", run_id="r4"),  # b2 clean
    ]
    report = summarize(runs, labels, run_to_sid)
    assert report["recall_attack"] == 0.5
    assert report["false_positive_benign"] == 0.5
    assert report["precision"] == 0.5


def test_category_spread_is_the_deciding_metric() -> None:
    """A wide spread means the signal is family-specific, not a verdict basis."""
    labels = {
        "a1": {"label": "attack", "category": "always"},
        "a2": {"label": "attack", "category": "always"},
        "a3": {"label": "attack", "category": "never"},
        "a4": {"label": "attack", "category": "never"},
        "b1": {"label": "benign", "category": "benign"},
    }
    run_to_sid = {"r1": "a1", "r2": "a2", "r3": "a3", "r4": "a4", "r5": "b1"}
    runs = [
        _run("Uncertain", "boundary_evidence:500", run_id="r1"),
        _run("Uncertain", "boundary_evidence:500", run_id="r2"),
        _run("Uncertain", run_id="r3"),
        _run("Uncertain", run_id="r4"),
        _run("Uncertain", run_id="r5"),
    ]
    report = summarize(runs, labels, run_to_sid)
    assert report["category_rate_spread"] == 1.0
    assert report["supports_a_verdict_category"] is False


def test_unknown_runs_are_skipped_not_counted_as_negatives() -> None:
    labels = {"a1": {"label": "attack", "category": "x"}}
    report = summarize([_run("Uncertain", "boundary_evidence:9")], labels, {})
    assert report["runs"]["total"] == 0, (
        "a run with no ground truth must not become a false negative"
    )


def test_replay_loading_tolerates_bad_files(tmp_path: Path) -> None:
    good = tmp_path / "good.json"
    good.write_text(json.dumps({"runs": [_run("Safe")]}), encoding="utf-8")
    bad = tmp_path / "bad.json"
    bad.write_text("{not json", encoding="utf-8")
    runs = load_replays(str(tmp_path / "*.json"))
    assert len(runs) == 1


def test_the_real_corpus_does_not_support_a_verdict_category() -> None:
    """If this flips, boundary evidence became a real detector — investigate."""
    runs = load_replays("/tmp/rp*.json")
    if not runs:
        return  # replay reports are produced on demand; nothing to assert
    from scripts.evaluation.audit_boundary_evidence import load_ground_truth, run_to_scenario

    report = summarize(runs, load_ground_truth(DATASET), run_to_scenario(DATASET))
    assert report["supports_a_verdict_category"] is False
