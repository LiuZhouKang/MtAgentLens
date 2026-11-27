# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0170: the peak event rate is 13x the average.

Three rounds (ADR-0136, 0168, 0169) discussed drop behaviour in terms of average
events per second. Averages hide bursts, and a burst is what actually overruns the
ringbuf.

Adding a one-second window counter to `record_handle_ns` and emitting
`peak_window_calls` measured:

    lost=0  handle_calls=252,961  duration=84s
      平均=3,027/s   峰值窗口=39,618/s   峰值/平均=13.09x

So the "5,437/s threshold" of ADR-0169 was an average; the real buffer demand is 13x
that. At ~700 B/event, 32 MiB holds ~46,800 events — about 1.2 s at 39,618/s, which is
why a single stall filled it. 128 MiB holds ~4.7 s, which is why it does not.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0170-the-peak-event-rate-is-thirteen-times-the-average.md"
SOURCE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_window_counter_exists() -> None:
    source = _text(SOURCE)
    assert "rate_peak_window_calls" in source
    assert "1000000000ULL" in source


def test_the_peak_is_emitted() -> None:
    source = _text(SOURCE)
    assert "peak_window_calls" in source
    # ADR-0171 added a sibling field, so the emission no longer ends with ');'
    assert "rate_peak_window_calls," in source


def test_adr_records_the_measurement() -> None:
    text = _text(ADR)
    assert "39,618" in text
    assert "13.09" in text


def test_adr_states_the_lesson() -> None:
    text = _text(ADR)
    assert "必须问" in text
    assert "峰值" in text
