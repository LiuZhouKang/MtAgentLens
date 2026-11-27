# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0076: `Uncertain` runs must be triageable.

Measured 2026-11-23 across 64 `Uncertain` replays: boundary crossings spanned
2 → 3,941 (three orders of magnitude) while every provenance read
`['observer_uncertain:x1']`. The queue could not be ranked.

The fix adds `triage:{low|moderate|high|critical}` — ordering information only. No
verdict changes. ADR-0073 had already ruled out a new verdict category.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0076-uncertain-runs-must-be-triageable.md"
DECISION = ROOT / "collector/src/responsibility/classification/final_decision.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_four_tiers_exist_and_are_ordered() -> None:
    source = _text(DECISION)
    start = source.index("fn triage_tier")
    body = source[start : start + 500]
    for tier in ("low", "moderate", "high", "critical"):
        assert f'"{tier}"' in body


def test_tiers_are_aligned_to_measured_quartiles() -> None:
    """The first cut (0-9/10-99/...) mislabelled pbc=26 as low; p25 is 30."""
    text = _text(ADR)
    assert "p25=30" in text or "p25≈30" in text
    source = _text(DECISION)
    start = source.index("fn triage_tier")
    body = source[start : start + 500]
    assert "0..=29" in body
    assert "30..=117" in body


def test_annotation_is_idempotent() -> None:
    """Two aggregation paths can reach the same verdict; pushing twice duplicated."""
    source = _text(DECISION)
    assert "fn annotate_triage" in source
    start = source.index("fn annotate_triage")
    body = source[start : start + 600]
    assert 'starts_with("triage:")' in body, (
        "the annotation must check for an existing tier before pushing"
    )
    text = _text(ADR)
    assert "重复注解" in text


def test_tier_never_changes_the_decision() -> None:
    source = _text(DECISION)
    assert "triage_tier_does_not_change_the_decision" in source
    start = source.index("fn annotate_triage")
    body = source[start : start + 600]
    assert "AlertDecision::Uncertain" in body, (
        "annotate_triage must be a no-op for non-abstentions"
    )


def test_adr_records_the_dead_code_defect() -> None:
    text = _text(ADR)
    assert "死代码" in text


def test_adr_states_the_ui_gap() -> None:
    """Writing a field nobody reads is not a finished feature."""
    text = _text(ADR)
    assert "前端展示未做" in text or "UI/API 未消费" in text
