# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0238: the accumulated action growth is negligible.

ADR-0229 made EXEC events produce ProcessExec actions (20-30 → 64 per capture) and ADR-0232
added ProcessExit (about 20). Measuring the cost: both together stay under 1% of actions
(44/8,492 and 20/8,492 in one capture), per-event handling is 179 ns against a 141-173 ns
baseline, and no events are dropped.

The cap worry does not apply either: DEFAULT_MAX_ACTIONS is 200,000 while these captures use
5,297-8,760 actions, so eviction never runs. The extra actions cost almost nothing and buy
the ability to detect container-internal shell commands.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0238-the-accumulated-action-growth-is-negligible.md"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_cap_is_far_above_the_measured_usage() -> None:
    assert "DEFAULT_MAX_ACTIONS: usize = 200_000;" in _text(BUFFER)


def test_adr_records_the_measured_shares() -> None:
    text = _text(ADR)
    assert "0.5%" in text
    assert "0.8%" in text


def test_adr_records_the_per_event_cost() -> None:
    text = _text(ADR)
    assert "179 ns" in text
    assert "dropped_events" in text


def test_adr_compares_with_the_expensive_change() -> None:
    text = _text(ADR)
    assert "+134% 事件率" in text
