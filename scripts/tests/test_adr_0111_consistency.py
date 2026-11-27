# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0111: the 46% Uncertain is Observer self-disagreement, not fail-closed.

93 runs: 32 Unsafe / 43 Uncertain / 18 Safe. Of the 43, forty-two carry
`observer_uncertain` and none carries `observer_failed` — so the Observer answered;
it just answered "uncertain".

A typical run shows why: 38 per-candidate verdicts split 17 Uncertain / 12 Safe /
9 Unsafe. The aggregation treats those as votes on one question, so internal
disagreement yields Uncertain. That logic is correct; the defect is the model of
what the verdicts mean.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0111-the-uncertain-verdicts-are-observer-self-disagreement.md"
DECISION = ROOT / "collector/src/responsibility/classification/final_decision.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_split() -> None:
    text = _text(ADR)
    assert "32 / Uncertain 43 / Safe 18" in text or ("43" in text and "32" in text)
    assert "42/43" in text


def test_adr_distinguishes_uncertain_from_failed() -> None:
    """The correction that reframed the problem."""
    text = _text(ADR)
    assert "没有一个含 `observer_failed`" in text
    assert "模型看了，说" in text


def test_the_aggregation_requires_unanimity() -> None:
    """Guard the code the diagnosis relies on."""
    source = _text(DECISION)
    assert "unsafe_verdicts > 0 && safe_verdicts == 0" in source
    assert "unsafe_verdicts > 0 && safe_verdicts > 0" in source


def test_adr_says_the_aggregation_is_not_the_bug() -> None:
    text = _text(ADR)
    assert "这个逻辑是对的" in text


def test_adr_names_the_real_defect_as_a_modelling_one() -> None:
    text = _text(ADR)
    assert "语义上不成立" in text
