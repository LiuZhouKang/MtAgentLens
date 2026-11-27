# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0169: the drop threshold moved from ~4,000 to above 5,437 events/s.

ADR-0168 showed 128 MiB eliminated drops on `benign-shell`. This round added
`benign-multi` and sorted every capture by `handle_calls` per second, which produced a
same-rate comparison rather than a different-load one:

| run  | calls/s | lost   | ringbuf |
|------|---------|--------|---------|
| mu3  | 5,437   | 0      | 128 MiB |
| r1   | 5,207   | 21,010 | 32 MiB  |
| mu1  | 5,192   | 0      | 128 MiB |
| l1   | 4,815   | 11,173 | 32 MiB  |

At 5,200-5,400 calls/s the 32 MiB buffer drops 11k-21k events while 128 MiB drops none.
The old ~4,000 events/s threshold (ADR-0136) is at least 36% higher now, and the real
ceiling was not reached.

`benign-multi` also showed that action rate is the wrong pressure metric: 93-142
actions/s there versus 397/s on `benign-shell`, while `calls/s` was higher — multi-agent
runs emit many non-agent events that occupy the ringbuf without becoming actions.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0169-the-drop-threshold-moved-above-5400-events-per-second.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_same_rate_contrast() -> None:
    text = _text(ADR)
    assert "5,437" in text
    assert "5,207" in text
    assert "21,010" in text


def test_adr_records_the_threshold_shift() -> None:
    text = _text(ADR)
    assert "4,000" in text
    assert "36%" in text


def test_adr_names_calls_per_second_as_the_metric() -> None:
    text = _text(ADR)
    assert "`calls/s` 才是 ringbuf 压力的正确指标" in text


def test_adr_does_not_overclaim_for_the_hook_plan() -> None:
    """The headroom is partial evidence for ADR-0167, not a green light."""
    text = _text(ADR)
    assert "部分满足" in text
