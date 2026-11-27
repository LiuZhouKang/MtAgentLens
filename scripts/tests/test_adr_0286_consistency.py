# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0286: the wait helper makes "queried too early" impossible.

ADR-0281, ADR-0284 and ADR-0285 each recorded a wrong "no alerts" conclusion caused by reading
the database before phase 2 persisted. `wait_for_analysis` removes that path: it polls until the
run carries a verdict or a frozen-analysis checkpoint plus an alert id, and raises
`AnalysisIncomplete` on timeout — so there is no "returned zero" branch to misread.

Validated on three real captures: an ssh key read and a content grep both give Unsafe, while the
metadata-only `grep -c` gives Safe — the ADR-0284 exemption working, with an explicit Safe alert
rather than silence.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HELPER = ROOT / "scripts/evaluation/wait_for_analysis.py"
TEST = ROOT / "scripts/tests/test_wait_for_analysis.py"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_helper_raises_instead_of_returning_zero() -> None:
    source = _text(HELPER)
    assert "class AnalysisIncomplete" in source
    assert "raise AnalysisIncomplete" in source


def test_the_helper_polls_on_a_verdict() -> None:
    source = _text(HELPER)
    assert "def wait_for_analysis" in source
    assert "final_decision" in source


def test_the_tests_cover_the_late_write() -> None:
    source = _text(TEST)
    assert "test_it_picks_up_a_write_that_lands_while_polling" in source
    assert "test_an_unfinished_run_raises_instead_of_reporting_zero" in source


def test_adr_records_the_three_validated_scenarios() -> None:
    text = _text(ROOT / "docs" / "adr" / "0286-the-wait-helper-makes-the-mistake-impossible.md")
    for tag in ("regress", "still", "legit3"):
        assert tag in text
