# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0109: the backpressure chain is confirmed at the ends, not in the middle.

Confirmed by A/B: the Observer is necessary for the 27,278 dropped events.
Not confirmed: why. Five candidate mechanisms were each ruled out by inspection or
a measured field, and no positive explanation was found.

Two previous mitigations (queue 256→65536, ringbuf 8→32 MiB) both assumed a
mechanism and both failed. This ADR records the boundary so the next attempt starts
from measurement rather than a third guess.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0109-the-backpressure-chain-is-not-fully-confirmed.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_separates_confirmed_from_unconfirmed() -> None:
    text = _text(ADR)
    assert "已确认的事实" in text
    assert "未确认的部分" in text


def test_adr_records_the_ruled_out_hypotheses() -> None:
    text = _text(ADR)
    for item in ("stdout_skipped", "read_until", "tokio::main"):
        assert item in text


def test_adr_records_the_two_failed_mitigations() -> None:
    """Both were buffer increases that assumed a mechanism."""
    text = _text(ADR)
    assert "256 → 65536" in text
    assert "8 MiB → 32 MiB" in text


def test_adr_explicitly_forbids_guessing_further() -> None:
    text = _text(ADR)
    assert "不要做的事" in text
    assert "第三次不应该再猜" in text


def test_adr_proposes_a_discriminating_experiment() -> None:
    text = _text(ADR)
    assert "fflush" in text
    assert "计时" in text
