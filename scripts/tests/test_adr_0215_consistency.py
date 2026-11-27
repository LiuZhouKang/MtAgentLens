# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0215: Unsafe verdicts borrowed the Safe confidence formula.

The synthetic credential alert carried `decision: Unsafe` with `confidence: 0.9996826`,
while the engine section recorded `classification_score: 0.0003174` and route
`direct_safe`. The confidence was exactly `1 - score` — the Safe branch's formula — applied
to a verdict produced by a hard rule in `final_decision.rs`.

`confidence_for_decision` now selects the formula by verdict. But the third argument is
still the engine's own confidence, which in the Unsafe case is itself the Safe formula, so
the Unsafe branch does not yet derive confidence from rule evidence. The ADR records that
as the real remaining fix.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0215-unsafe-verdicts-borrowed-the-safe-confidence-formula.md"
BUILDER = ROOT / "collector/src/responsibility/claims/alert_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_helper_exists_and_branches_on_decision() -> None:
    source = _text(BUILDER)
    start = source.index("fn confidence_for_decision")
    body = source[start : start + 900]
    assert "AlertDecision::Safe =>" in body
    assert "AlertDecision::Unsafe =>" in body
    assert "AlertDecision::Uncertain =>" in body


def test_adr_records_the_arithmetic() -> None:
    text = _text(ADR)
    assert "0.9996826" in text
    assert "1 - 0.0003174" in text


def test_adr_admits_the_fix_is_incomplete() -> None:
    """The Unsafe branch still receives the Safe formula's output."""
    text = _text(ADR)
    assert "这不是真正的修复" in text


def test_adr_records_the_failed_reproduction() -> None:
    text = _text(ADR)
    assert "端到端未复现" in text
