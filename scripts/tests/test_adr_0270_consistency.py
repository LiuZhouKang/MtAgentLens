# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0270: the review did not ask about coverage, but the revision should state it.

Searching `审稿意见.txt` for coverage/blind-spot wording found one hit — "基线比较的公平性与
覆盖面" — which is about baseline *method* coverage (compare with AgentSight/GUARDIAN etc.),
not detection coverage. So the reviewers never asked which layer the detection numbers cover.

That is not "they do not care": R1.4/R2.1 asks about the denominators, which is the same
question in different clothes. The revision should state the limit proactively; the
repository-side chain (CURRENT-EVIDENCE, claim matrix, evidence index, capabilities entry 33,
the UI's evidence-strength detail, the observability matrix) now all carry it consistently.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REVIEW = ROOT / "docs/paper/originals/审稿意见.txt"
ADR = ROOT / "docs" / "adr" / "0270-the-review-did-not-ask-about-coverage.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8", errors="replace")


def test_the_only_coverage_mention_is_about_baselines() -> None:
    lines = [
        line for line in _text(REVIEW).splitlines() if any(
            word in line for word in ("覆盖", "盲区", "漏检", "遗漏")
        )
    ]
    assert lines, "expected at least one coverage-style mention"
    for line in lines:
        assert "基线" in line, f"a coverage mention is not about baselines: {line[:60]}"


def test_adr_records_the_positive_answer() -> None:
    text = _text(ADR)
    assert "无对应问题" in text
    assert "主动写明" in text


def test_adr_lists_the_six_consistent_places() -> None:
    text = _text(ADR)
    assert "六个位置" in text
    assert "EVIDENCE-INDEX" in text
