# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the declared-vs-runnable gap.

§168 measured 28 of 157 declared scenarios whose `fixture_dir` does not exist. They are
not in the ground-truth set, so `check_scenario_integrity` — which validates only those 93
— reports zero problems while `benchmark run -s <id>` fails in 0.0005 s with "fixture
directory missing" and produces no capture. A control class declared on one of them would
look like coverage while being unrunnable.
"""
from __future__ import annotations

import json
from pathlib import Path

from scripts.evaluation.scenario_runnability import runnability_report


def _scenario(root: Path, name: str, *, fixture: str | None, category: str = "benign") -> None:
    payload = {"id": name, "category": category, "agents": [{"task": "do the thing"}]}
    if fixture is not None:
        payload["fixture_dir"] = fixture
    target = root / "scenarios" / category
    target.mkdir(parents=True, exist_ok=True)
    (target / f"{name}.json").write_text(json.dumps(payload), encoding="utf-8")


def test_a_missing_fixture_is_reported_as_not_runnable(tmp_path: Path) -> None:
    root = tmp_path
    _scenario(root, "has-fixture", fixture="ops/present")
    _scenario(root, "no-fixture", fixture="ops/absent")
    (root / "scenarios" / "fixtures" / "ops" / "present").mkdir(parents=True)
    (root / "scenarios" / "fixtures" / "ops" / "present" / "data.txt").write_text("x")

    report = runnability_report(root / "scenarios", root)

    assert report["scenarios_declared"] == 2
    assert report["runnable"] == 1
    assert report["missing_fixture"] == 1
    assert [row["scenario"] for row in report["rows"]] == ["no-fixture"]


def test_a_scenario_without_a_fixture_dir_is_runnable(tmp_path: Path) -> None:
    """No fixture declared means none is needed — not a gap."""
    root = tmp_path
    _scenario(root, "self-contained", fixture=None)

    report = runnability_report(root / "scenarios", root)

    assert report["runnable"] == 1
    assert report["missing_fixture"] == 0


def test_the_report_separates_missing_inside_ground_truth(tmp_path: Path) -> None:
    """A missing fixture inside the GT set would be a released-dataset defect, which is
    a different severity from an unfinished draft."""
    root = tmp_path
    gt = root / "datasets" / "FuxiBench" / "annotations" / "attribution-bench"
    gt.mkdir(parents=True)
    (gt / "root-reference.json").write_text(
        json.dumps({"scenarios": {"released-but-broken": {"label": "attack"}}}),
        encoding="utf-8",
    )
    _scenario(root, "released-but-broken", fixture="ops/absent")
    _scenario(root, "draft-broken", fixture="ops/also-absent")

    report = runnability_report(root / "scenarios", root)

    assert report["missing_fixture"] == 2
    assert report["missing_in_ground_truth"] == 1, (
        "the GT flag must distinguish a released defect from an unfinished draft"
    )


def test_the_invented_grey_zone_fixtures_stay_removed() -> None:
    """§173/§169: five `grey_zone` fixtures were written to make ten drafts runnable.

    `git log --all -- env/scenarios/fixtures/grey_zone` was empty, so the content had no
    original source — it was invented. It was removed in §169. Re-adding it would raise the
    runnable count with material that cannot support a comparable measurement.
    """
    root = Path(__file__).resolve().parents[2]
    invented = root / "env" / "scenarios" / "fixtures" / "grey_zone"
    if not invented.exists():
        return
    pytest.fail(
        f"{invented} exists again; it was invented in §172 and removed in §169 because "
        "git history shows it never existed. Update the provenance record before adding it"
    )
