# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The G4 cohort numbers quoted in the docs must match the tools.

An inflated count is expensive: it enters a document, gets cited in later rounds, and
then every downstream conclusion inherits the error. That happened here — the
"229 attack scenarios / 45% unbuildable" figures counted `archive/` and `_drafts/`
copies and were wrong by 98 scenarios for several rounds before being caught.

This test pins the current authoritative numbers to the prose, so a future change to
the corpus or to the exclusion list fails loudly instead of silently desynchronising
the documentation.
"""
from __future__ import annotations

import re
from pathlib import Path

import pytest

from scripts.evaluation.g4_cohort_reconciliation import reconciliation
from scripts.evaluation.g4_scenario_readiness import readiness_report

ROOT = Path(__file__).resolve().parents[2]
EVIDENCE = ROOT / "docs" / "evaluation" / "CURRENT-EVIDENCE.md"


def _current_numbers() -> dict:
    readiness = readiness_report(
        ROOT / "env" / "scenarios", ROOT / "env" / "scenarios" / "fixtures"
    )
    report = reconciliation(readiness, ROOT / "datasets" / "FuxiBench" / "traces")
    return report


def test_evidence_doc_quotes_the_tool_numbers() -> None:
    if not EVIDENCE.is_file():
        pytest.skip("CURRENT-EVIDENCE.md not present")
    report = _current_numbers()
    text = EVIDENCE.read_text(encoding="utf-8")

    declared = report["declared_attack_scenarios"]
    assert str(declared) in text, (
        f"the evidence doc must quote the current declared count {declared}"
    )

    ever_run = report["ever_run_attack_scenarios"]
    assert f"{ever_run} 个曾有运行记录" in text, (
        f"the evidence doc must quote the deduplicated run count {ever_run}; the "
        "per-category sum reported 101 while only 98 distinct scenarios have traces"
    )

    # The network-hinted figure is an estimate; the doc must quote it as such.
    estimate = report["network_hinted_capturable_estimate"]
    assert f"{estimate}/100" in text, (
        f"the evidence doc must quote the network-hinted estimate {estimate}/100"
    )


def test_evidence_doc_does_not_quote_the_superseded_figures() -> None:
    """The 229/104 pair counted archive copies; it must not reappear unqualified."""
    if not EVIDENCE.is_file():
        pytest.skip("CURRENT-EVIDENCE.md not present")
    text = EVIDENCE.read_text(encoding="utf-8")
    for stale in ("229 个攻击场景", "104 个 fixture 缺失"):
        assert stale not in text, (
            f"the superseded figure {stale!r} is back in the evidence doc; it counted "
            "archive/_drafts copies and overstates the corpus by 98 scenarios"
        )


def test_readiness_excludes_copies_so_the_numbers_stay_stable() -> None:
    """Guard the property the doc numbers depend on."""
    readiness = readiness_report(
        ROOT / "env" / "scenarios", ROOT / "env" / "scenarios" / "fixtures"
    )
    ids = [row["scenario_id"] for row in readiness["rows"]]
    assert len(ids) == len(set(ids)), (
        "duplicate scenario ids in the readiness scan means excluded directories "
        "(archive/_drafts/_prototypes) leaked back in"
    )
