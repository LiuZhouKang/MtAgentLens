# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0117: the 42 attack abstentions have two different causes.

Classified by stored provenance first token: 25 `observer_uncertain`, 17
`hard_violation`. The 17 are stale rows (their "credential reads" are fixtures or
/tmp, which the current engine excludes); the 25 are genuine model abstentions.

Sampling those 25 shows they are NOT "insufficient evidence": the Observer marked
20–70 candidates explicitly Safe and only a few Uncertain.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0117-attack-abstentions-have-two-causes.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_two_cause_split() -> None:
    text = _text(ADR)
    assert "25" in text and "17" in text
    assert "observer_uncertain" in text
    assert "hard_violation" in text


def test_adr_distinguishes_data_from_capability() -> None:
    text = _text(ADR)
    assert "数据问题" in text
    assert "模型能力上限" in text


def test_adr_records_the_safe_majority_observation() -> None:
    """The Observer marked most candidates explicitly Safe."""
    text = _text(ADR)
    assert "24" in text and "6" in text
    assert "不是\"证据不足\"" in text or "不是「证据不足」" in text
