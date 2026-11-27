# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0122: the exit-time aggregation flush was two linear scans — the drop cause.

ADR-0108 proved the Observer was necessary for ringbuf drops; ADR-0109 ruled out
five mechanisms and forbade further guessing; ADR-0110 added the instrumentation.

Measured with it: `flush_over_1ms = 0` and `handle_ns_avg = 1.4 µs` rule out pipe
backpressure and tracker cost, while `handle_ns_max = 0.6 s` points at a single
stall. `flush_pid_file_opens` scanned the 4096-entry table twice on every EXIT.

Merging the two scans into one in-place compaction took `lost` from 20,447 to 0.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0122-flush-on-exit-is-two-linear-scans.md"
SOURCE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_flush_is_a_single_pass() -> None:
    source = _text(SOURCE)
    start = source.index("static void flush_pid_file_opens")
    end = source.index("static void sig_handler", start)
    body = source[start:end]
    assert body.count("for (int i = 0; i < hash_count; i++)") == 0, (
        "both O(n) scans must be gone"
    )
    assert "while (i < hash_count)" in body
    assert "hash_count--" in body


def test_adr_records_the_measured_before_and_after() -> None:
    text = _text(ADR)
    assert "20,447" in text
    assert "606,591" in text
    assert "209,877" in text


def test_adr_records_which_hypotheses_were_ruled_out() -> None:
    text = _text(ADR)
    assert "flush_over_1ms" in text
    assert "排除" in text


def test_adr_keeps_the_unmeasured_caveat() -> None:
    """A single max sample is not a distribution."""
    text = _text(ADR)
    assert "不是分布" in text
