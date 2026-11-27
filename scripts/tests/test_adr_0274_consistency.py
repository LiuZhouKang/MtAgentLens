# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0274: the FileOpen duplicates also vanished with the EXEC fix.

Searching all action types for duplicates after ADR-0273 found ProcessExec at zero but FileOpen
at 9,518 groups (0.59%) across 80 captures. One capture had 541 groups repeated exactly 4 times
at the same nanosecond and path — too regular to be ordinary concurrency.

Re-running the same scenario (`benign-shell`) on the fixed code gave 2,463 FileOpen groups, all
unique. So the duplicates were a side effect of the EXEC bug: before the fix each EXEC produced
two actions, one through the same path the FILE_* actions use, and that apparently advanced the
per-process buffer state twice.

The mechanism is inferred, not verified — only the outcome was measured.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0274-the-file-open-duplicates-were-also-caused-by-the-exec-bug.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_counts() -> None:
    text = _text(ADR)
    assert "9,518" in text
    assert "2,463" in text


def test_adr_records_the_extreme_case() -> None:
    text = _text(ADR)
    assert "541" in text
    assert "4 次" in text


def test_adr_separates_outcome_from_mechanism() -> None:
    text = _text(ADR)
    assert "机制推断" in text
    assert "未验证具体机制" in text


def test_adr_admits_the_single_scenario_retest() -> None:
    text = _text(ADR)
    assert "只重测了一个场景" in text
