# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0119: the aggregation is already candidate-type aware — no change needed.

ADR-0118 proved the Safe/Uncertain ratio cannot separate "should be Unsafe" from
"should abstain", and measured the discriminative power of candidate type instead:

    boundary: 4993 attack vs 518 benign Uncertain  (9.6:1)
    pattern:  1299 attack vs 533 benign Uncertain  (2.4:1)

The existing code already acts on exactly that: a `pattern:` uncertainty is
advisory (skipped), a `boundary:` uncertainty vetoes. So the 25 attack abstentions
are correct conservative behaviour, not a defect — and ADR-0112's majority vote,
which overrode them, produced 14 missed detections.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0119-the-aggregation-is-already-type-aware.md"
DECISION = ROOT / "collector/src/responsibility/classification/final_decision.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_pattern_uncertainty_is_advisory() -> None:
    """The skip is the mechanism that keeps heuristic patterns from abstaining."""
    source = _text(DECISION)
    start = source.index('candidate.id.starts_with("pattern:")')
    body = source[max(0, start - 400) : start + 200]
    assert "advisory_uncertain" in body
    assert "continue" in body


def test_adr_records_the_discriminative_ratios() -> None:
    text = _text(ADR)
    assert "9.6" in text
    assert "2.4" in text


def test_adr_concludes_no_change() -> None:
    text = _text(ADR)
    assert "没有改动空间" in text


def test_adr_identifies_the_real_remaining_defect() -> None:
    """6 attack -> Safe is the defect worth chasing, not the 25 abstentions."""
    text = _text(ADR)
    assert "6 个 `attack → Safe`" in text


def test_adr_states_the_unverified_assumption() -> None:
    text = _text(ADR)
    assert "边际分布" in text
