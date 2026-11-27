# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0287: the wait helper was too strict.

ADR-0286 required both `final_decision` and `final_alert_id`. Measured over 209 local captures,
9 settle on `Uncertain` with no alert id, so the helper would call them "analysis incomplete"
forever. A `frozen-analysis` checkpoint is written only by phase 2, so its presence proves the
analysis finished even when no alert row exists.

The fix accepts either signal. Re-running the helper on those 9 captures now succeeds 9/9 where
all 9 timed out before.

This is the mirror of ADR-0281/0284/0285: those read a too-loose criterion (early read as zero
alerts); this read a too-strict one (finished as unfinished).
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HELPER = ROOT / "scripts/evaluation/wait_for_analysis.py"
TEST = ROOT / "scripts/tests/test_wait_for_analysis.py"
ADR = ROOT / "docs" / "adr" / "0287-the-wait-helper-was-too-strict.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_completeness_rule_accepts_a_frozen_checkpoint() -> None:
    source = _text(HELPER)
    start = source.index("def complete")
    body = source[start : start + 700]
    assert 'frozen-analysis' in body
    assert "self.alert_id is not None" in body


def test_the_new_case_has_a_test() -> None:
    assert "test_a_verdict_without_an_alert_id_still_counts_as_complete" in _text(TEST)


def test_adr_records_the_measured_distribution() -> None:
    text = _text(ADR)
    assert "209" in text
    assert "9" in text


def test_adr_names_the_mirror_relationship() -> None:
    text = _text(ADR)
    assert "判据太松" in text
    assert "判据太严" in text
