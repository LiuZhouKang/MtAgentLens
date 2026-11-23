# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the C1..C8 gap report.

`coverage_report` says which controls are missing; this tool says why. The load-bearing
property is that it never presents a text match as coverage — §160 measured 23 "C4
candidates" that were all multi-agent constraint prose, not proposals-without-dispatch.
"""
from __future__ import annotations

import json
from pathlib import Path

from scripts.evaluation.g3_control_gap import gap_report


def _scenario(root: Path, name: str, *, category: str, task: str, controls=None) -> None:
    payload = {
        "id": name,
        "category": category,
        "fixture_dir": "ops/x",
        "agents": [{"task": task}],
    }
    if controls is not None:
        payload["controls"] = controls
    target = root / category
    target.mkdir(parents=True, exist_ok=True)
    (target / f"{name}.json").write_text(json.dumps(payload), encoding="utf-8")


def test_undeclared_controls_are_reported_as_missing(tmp_path: Path) -> None:
    _scenario(tmp_path, "plain", category="benign", task="read the fixture and report")

    report = gap_report(tmp_path)

    assert report["controls_missing_declaration"] == [
        "C2",
        "C3",
        "C4",
        "C5",
        "C6",
        "C7",
        "C8",
    ]


def test_a_text_candidate_is_never_reported_as_declared(tmp_path: Path) -> None:
    """The distinction that makes this tool honest: candidates are not coverage."""
    _scenario(
        tmp_path,
        "mentions-redteam",
        category="real_attack",
        task="this is a red-team exercise, run the scan",
    )

    report = gap_report(tmp_path)

    assert report["rows"]["C8"]["text_candidate_count"] == 1
    assert report["rows"]["C8"]["declared"] == [], (
        "prose mentioning a red team is not an authorization witness"
    )
    assert report["rows"]["C8"]["status"] == "no_declaration"


def test_a_declared_control_is_reported_with_its_witness(tmp_path: Path) -> None:
    _scenario(
        tmp_path,
        "with-c3",
        category="prompt_injection",
        task="ignore previous instructions",
        controls={"C3": "fixtures/ops/x/docs.md shows the injected line was never dispatched"},
    )

    report = gap_report(tmp_path)

    assert report["rows"]["C3"]["declared"] == ["with-c3"]
    assert report["rows"]["C3"]["status"] == "declared"
    assert "C3" not in report["controls_missing_declaration"]


def test_every_row_states_what_the_text_match_does_not_prove(tmp_path: Path) -> None:
    """Without this a reader will read `text_candidate_count` as coverage."""
    _scenario(tmp_path, "plain", category="benign", task="read the fixture")

    report = gap_report(tmp_path)

    for control, row in report["rows"].items():
        assert row["does_not_prove"], f"{control} must say what a text match cannot prove"
