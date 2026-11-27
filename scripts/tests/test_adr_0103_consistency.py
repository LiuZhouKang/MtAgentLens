# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0103: partial Observer success is discarded, and ADR-0102 overreached.

ADR-0102 concluded the Observer produced no successful sample. Attempt-level logs
refute that: one request succeeded in 15.9 s with 490 output tokens.

But the verdict still says `observer_failed`, because the review loop treats the
batch as all-or-nothing — one timeout discards every sibling's observations.

So the 71 seconds are not "buying nothing"; they are buying an analysis that is
then thrown away.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0103-partial-observer-success-is-discarded.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_corrects_the_previous_claim() -> None:
    text = _text(ADR)
    assert "这个说法错了" in text
    assert "15,883" in text


def test_the_all_or_nothing_handling_is_identified() -> None:
    text = _text(ADR)
    assert "整批" in text
    assert "break" in text


def test_the_profile_points_exist() -> None:
    source = _text(RUNTIME)
    assert '__mem!("before_review_request")' in source
    assert '__mem!("review_request_done")' in source


def test_adr_keeps_the_previous_ab_measurement_valid() -> None:
    """The 87 s vs 12.5 s comparison and identical verdicts still hold."""
    text = _text(ADR)
    assert "A/B 数据仍然有效" in text


def test_adr_orders_the_next_steps() -> None:
    """Fix partial retention before optimising timeouts."""
    text = _text(ADR)
    assert "不能先优化超时" in text
