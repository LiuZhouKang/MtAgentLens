# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0271: the review response distinguished two kinds of coverage.

The R1.4/R2.1 section said "不得只引用 PP 而隐去执行覆盖" — execution coverage, i.e. whether
the 58 attacks actually ran (6 had marker=false). It said nothing about *layer* coverage: which
observation layer the executed behaviour is visible in.

The two are independent. An attack can execute (execution coverage fine) yet happen inside a
container (layer coverage absent). Reporting only the first implies "if it ran, we saw it".

The section now adds the second limit, and a check of the whole file found the other three
"覆盖" mentions are different concepts (identity partition coverage, correlation coverage), so
no further edits are needed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RESPONSE = ROOT / "docs/paper/REVIEW-RESPONSE-EVIDENCE-2026-10-26.md"
ADR = ROOT / "docs" / "adr" / "0271-the-review-response-confused-two-kinds-of-coverage.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_both_coverage_kinds_are_named() -> None:
    text = _text(RESPONSE)
    assert "执行覆盖" in text
    assert "还有一层限定" in text


def test_the_layer_limit_carries_the_rate() -> None:
    text = _text(RESPONSE)
    assert "11%" in text
    assert "ADR-0253" in text


def test_the_other_coverage_mentions_are_different_concepts() -> None:
    """Only R1.4 concerns detection coverage; the rest are identity/correlation coverage."""
    text = _text(RESPONSE)
    assert "身份分区覆盖" in text
    assert "关联覆盖" in text


def test_adr_lists_seven_places() -> None:
    text = _text(ADR)
    assert "七个位置" in text
    assert "REVIEW-RESPONSE-EVIDENCE" in text
