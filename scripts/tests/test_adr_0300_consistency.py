# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0300: the remaining "return 0 on error" handlers are feature counters.

ADR-0291 widened the search. Eight `except sqlite3.Error: return 0` sites remain in the
evaluation scripts. Spot-checking two — `audit_detection_baseline.count` (feeds a feature
vector) and `g3_capture_integrity._count` (builds a table inventory) — shows they are numeric
counters, not verdicts. For a counter, 0 for a missing table is a defensible feature value;
changing it to None would force None-handling through every sum and threshold.

So they stay, distinguished from the three verdict-bearing sites already fixed (zero abnormal
alerts, zero assessments, "clean baseline"). The open risk: whether any of the remaining six is
used as a pass/fail predicate.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0300-the-remaining-zero-on-error-handlers-are-feature-counters.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_eight_sites() -> None:
    text = _text(ADR)
    assert "8 处" in text
    assert "audit_detection_baseline" in text
    assert "g3_capture_integrity" in text


def test_adr_distinguishes_verdict_from_counter() -> None:
    text = _text(ADR)
    assert "特征计数" in text
    assert "判决" in text


def test_adr_records_the_six_site_check() -> None:
    text = _text(ADR)
    assert "NO_DATA" in text
    assert "INCOMPLETE" in text
    assert "没有一处把计数结果当作" in text
