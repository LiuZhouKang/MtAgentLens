# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0171: the 100 ms peak is 78,360/s — 128 MiB has only 2.45 s of headroom.

ADR-0170 measured a 1 s window peak 13x the average. A 1 s window still averages ten
100 ms slices, and the ringbuf only needs to survive the shortest burst that exceeds its
drain rate, so the finer window is the binding constraint.

A 100 ms window was added and reports `peak_fine_per_s`:

    lost=0  calls=238,764  duration=83s
      平均=2,889/s   1s峰值=42,671/s   100ms峰值=78,360/s

At ~700 B/event, 32 MiB holds 47,935 events (0.61 s at that peak) and 128 MiB holds
191,740 (2.45 s). If read/write hooks double the event rate, 128 MiB drops to 1.22 s —
below the 0.6 s and 1.96 s stalls already recorded in ADR-0122/0136.

So ADR-0167's "the headroom makes hooks safer" was too optimistic: the precondition is
not partially met, it is not met.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0171-the-hundred-millisecond-peak-bounds-the-headroom.md"
SOURCE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_fine_window_exists() -> None:
    source = _text(SOURCE)
    assert "rate_peak_fine_calls" in source
    assert "100000000ULL" in source


def test_the_fine_peak_is_emitted() -> None:
    source = _text(SOURCE)
    assert "peak_fine_per_s" in source


def test_adr_records_the_measurement() -> None:
    text = _text(ADR)
    assert "78,360" in text
    assert "2.45" in text


def test_adr_corrects_the_hook_optimism() -> None:
    text = _text(ADR)
    assert "不满足" in text
