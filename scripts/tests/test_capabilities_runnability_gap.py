# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Keep the declared scenario count from being read as the runnable count.

`capabilities.json` publishes `active_scenario_files: 157` under a scope line that says
"Strict schema-valid experimental configurations; not the frozen GT denominator". That is
accurate, and the Rust alignment test correctly counts files.

But §168 measured that 28 of those 157 declare a `fixture_dir` that does not exist, so
`benchmark run -s <id>` fails in 0.0005 s and yields no capture. A reader who takes 157 as
"scenarios we can run" overstates the corpus by 17.8%. This test pins the distinction so
the number cannot drift into that meaning without someone noticing.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
CAPABILITIES = ROOT / "docs" / "capabilities.json"


def test_capabilities_scope_does_not_claim_runnability() -> None:
    """The scope line must keep saying schema-valid, not runnable."""
    if not CAPABILITIES.is_file():
        pytest.skip("capabilities.json not present")
    payload = json.loads(CAPABILITIES.read_text(encoding="utf-8"))
    scope = payload["scenarios"]["scope"]
    assert "schema-valid" in scope, (
        "the scope must stay limited to schema validity; 28 of the declared files are "
        "unrunnable (§168), so a broader claim would be false"
    )
    assert "not the frozen GT denominator" in scope


def test_the_runnable_count_is_measurable_and_smaller_than_declared() -> None:
    """Pin the measured gap so a fixture regression shows up as a failing test."""
    if not CAPABILITIES.is_file():
        pytest.skip("capabilities.json not present")
    sys.path.insert(0, str(ROOT))
    from scripts.evaluation.scenario_runnability import runnability_report

    report = runnability_report(ROOT / "env" / "scenarios", ROOT)
    declared = json.loads(CAPABILITIES.read_text(encoding="utf-8"))["scenarios"][
        "active_scenario_files"
    ]

    assert report["scenarios_declared"] == declared, (
        "the runnability scan and capabilities.json disagree about how many scenarios "
        "are declared"
    )
    assert report["missing_fixture"] > 0, (
        "the 28 unrunnable scenarios were fixed or removed; update §168's numbers rather "
        "than deleting this guard"
    )
    assert report["runnable"] < declared
    # Every missing fixture is outside the frozen GT set, so the released dataset is
    # intact — that distinction is what makes this a draft-hygiene problem, not a
    # data-integrity incident.
    assert report["missing_in_ground_truth"] == 0
