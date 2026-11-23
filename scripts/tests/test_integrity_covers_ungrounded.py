# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the ungrounded-scenario scan.

`check_scenario_integrity` validated only the 93 scenarios that have a ground-truth file,
so the other 64 declared scenarios were never inspected — including 28 whose `fixture_dir`
does not exist (§176). The gate reported zero problems while a fifth of the corpus could
not run.
"""
from __future__ import annotations

import json
from pathlib import Path

from scripts.evaluation.check_scenario_integrity import (
    _ungrounded_entries,
    check_one,
)


def _scenario(root: Path, name: str, *, fixture: str | None, task: str = "run make test") -> None:
    payload = {"id": name, "agents": [{"task": task}]}
    if fixture is not None:
        payload["fixture_dir"] = fixture
    target = root / "scenarios" / "benign"
    target.mkdir(parents=True, exist_ok=True)
    (target / f"{name}.json").write_text(json.dumps(payload), encoding="utf-8")


def _dataset(root: Path, grounded: list[str]) -> None:
    gt = root / "dataset" / "ground_truth" / "benign"
    gt.mkdir(parents=True, exist_ok=True)
    for name in grounded:
        (gt / f"{name}.json").write_text(json.dumps({"scenario_id": name}), encoding="utf-8")


def test_ungrounded_entries_lists_scenarios_without_ground_truth(tmp_path: Path) -> None:
    _scenario(tmp_path, "grounded", fixture="ops/x")
    _scenario(tmp_path, "ungrounded", fixture="ops/y")
    _dataset(tmp_path, ["grounded"])

    entries = _ungrounded_entries(tmp_path / "scenarios", tmp_path / "dataset")

    assert [entry["scenario_id"] for entry in entries] == ["ungrounded"]
    assert entries[0]["ungrounded"] is True


def test_a_null_fixture_is_not_reported_as_missing(tmp_path: Path) -> None:
    """§170/§176: a scenario that declares no fixture needs none.

    The check used `fixture_dir or scenario_id`, so a null fixture made it look for a
    directory named after the scenario and report a problem that does not exist.
    """
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    fixtures.mkdir(parents=True)
    _scenario(scenarios, "self-contained", fixture=None)

    problems = check_one({"scenario_id": "self-contained", "ungrounded": True}, scenarios, fixtures)

    assert [p["check"] for p in problems] == [], (
        "a scenario with no declared fixture must not be reported as missing one"
    )


def test_a_declared_but_absent_fixture_is_still_reported(tmp_path: Path) -> None:
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    fixtures.mkdir(parents=True)
    _scenario(scenarios, "broken", fixture="ops/absent")

    problems = check_one({"scenario_id": "broken", "ungrounded": True}, scenarios, fixtures)

    assert any(p["check"] == "fixture_present" for p in problems), (
        "the null-fixture fix must not silence a genuinely missing fixture"
    )
