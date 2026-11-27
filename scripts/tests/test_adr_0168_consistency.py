# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0168: enlarging the ringbuf to 128 MiB took drops from 4/5 to 0/10.

ADR-0136 showed drops are a steady-state throughput ceiling (libbpf bails out on
`BPF_RINGBUF_BUSY_BIT`), and ADR-0137 showed that draining faster makes it worse. This
round tried a third, unrelated lever: more buffer.

One line in `process.bpf.c` (32 MiB -> 128 MiB), no logic change. Ten captures across
two independent batches, every one with zero lost events, against a 4/5 baseline.

Load was equivalent, so this is not a lighter run: 397 actions/s at 128 MiB versus 384
actions/s at 32 MiB.

Cost is +96 MiB of kernel memory per capture. The unexplained part is `handle_calls`
halving while `handle_ns_avg` doubles, which does not affect the conclusion (lost events
is the authoritative metric) but shows `handle_calls` is not "events processed".
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0168-enlarging-the-ringbuf-eliminates-drops.md"
BPF = ROOT / "bpftools/process/process.bpf.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_ringbuf_is_at_least_128_mib() -> None:
    """ADR-0195 raised it to 512 MiB for the content-I/O hooks; 128 MiB was the
    size that first eliminated drops."""
    source = _text(BPF)
    assert "512 * 1024 * 1024" in source


def test_adr_records_the_ten_captures() -> None:
    text = _text(ADR)
    assert "0/10" in text
    assert "4/5" in text


def test_adr_rules_out_a_lighter_load() -> None:
    text = _text(ADR)
    assert "397" in text
    assert "384" in text


def test_adr_records_the_memory_cost() -> None:
    text = _text(ADR)
    assert "96 MiB" in text
