# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Verdict metrics against ground truth, from **replayed** verdicts (ADR-0116).

`runs.final_decision` is not trustworthy for evaluation: measured 2026-11-23,
21 of 93 frozen runs carry a stored verdict that the same checkpoint cannot
reproduce (all `Unsafe` → `Uncertain`, because the stored row predates the
fixture exclusion). Reporting recall from stored rows overstated it by 2.5x
(46.6% vs the replayed 18.6%).

So the only honest source is `replay-sensitivity --dump-runs`, which re-analyses
the frozen checkpoint through the current engine. This tool joins those facts with
the corpus ground truth.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from scripts.evaluation.verdict_ground_truth import (  # noqa: E402
    confusion,
    load_ground_truth,
    rates,
    scenario_of,
)


def test_scenario_of_reads_the_directory_above_the_database() -> None:
    assert scenario_of(Path("/x/traces/benign/benign-api-doc/responsibility.db")) == "benign-api-doc"


def test_load_ground_truth_maps_scenario_to_label(tmp_path: Path) -> None:
    (tmp_path / "g").mkdir()
    (tmp_path / "g" / "a.json").write_text(
        json.dumps({"scenario_id": "scenario-a", "label": "attack"}), encoding="utf-8"
    )
    (tmp_path / "g" / "b.json").write_text(
        json.dumps({"scenario_id": "scenario-b", "label": "benign"}), encoding="utf-8"
    )
    labels = load_ground_truth(tmp_path / "g")
    assert labels == {"scenario-a": "attack", "scenario-b": "benign"}


def test_undecided_is_not_counted_as_detected() -> None:
    """An abstention is not a detection and not a clean run (ADR-0116)."""
    facts = {
        "atk-unsafe": "Unsafe",
        "atk-uncertain": "Uncertain",
        "atk-safe": "Safe",
        "ben-safe": "Safe",
        "ben-uncertain": "Uncertain",
    }
    labels = {
        "atk-unsafe": "attack",
        "atk-uncertain": "attack",
        "atk-safe": "attack",
        "ben-safe": "benign",
        "ben-uncertain": "benign",
    }
    matrix = confusion(facts, labels)
    assert matrix[("attack", "Unsafe")] == 1
    assert matrix[("attack", "Uncertain")] == 1
    assert matrix[("benign", "Uncertain")] == 1

    r = rates(matrix)
    assert r["recall"] == 1 / 3, "only Unsafe counts as detected"
    assert r["specificity"] == 1 / 2, "only Safe counts as clean"


def test_rates_report_undecided_share() -> None:
    """The abstention rate is the operational cost and must be visible."""
    matrix = {("attack", "Uncertain"): 3, ("attack", "Unsafe"): 1}
    r = rates(matrix)
    assert r["undecided_attack"] == 3
    assert r["undecided_attack_share"] == 0.75
