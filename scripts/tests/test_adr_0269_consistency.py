# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0269: the review index also omitted the coverage limit.

`EVIDENCE-INDEX.md` maps each review question to the evidence that answers it. The row for
R1.4/R2.1 (denominators and test independence) cites the detection numbers 58/35 but its
"核对重点" said only that PP and ITT are reported separately — nothing about coverage.

That makes the third paper-facing document to lack the same fact: CURRENT-EVIDENCE was stale
on it, the claim matrix omitted it, and the review index left it out of its check-list. All
three are what a reviewer reads.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INDEX = ROOT / "docs/evaluation/EVIDENCE-INDEX.md"
ADR = ROOT / "docs" / "adr" / "0269-the-review-index-omitted-the-coverage-limit.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_detection_row_carries_the_limit() -> None:
    text = _text(INDEX)
    assert "覆盖范围限定" in text
    assert "11%" in text


def test_the_row_names_the_tool() -> None:
    text = _text(INDEX)
    assert "run_shell" in text


def test_adr_records_the_third_document() -> None:
    text = _text(ADR)
    assert "三份论文关键文档" in text
    assert "过时" in text and "缺失" in text


def test_adr_records_the_lesson() -> None:
    text = _text(ADR)
    assert "主动搜索" in text
