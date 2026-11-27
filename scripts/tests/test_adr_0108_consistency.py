# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0108: the Observer blocks the ringbuf consumer, losing 27,278 events.

`capture_quality:degraded` turned out not to be a judgement bug: one Process source
had `lost = 27,278`, and the full drop breakdown attributes every one of them to
`ringbuf_full_dropped`.

The BPF source already documents the cause — the 32 MiB ringbuf was raised from
8 MiB because the single consumer stalls in the inline Observer LLM call, and it
still overflows.

So a latency problem is actually a data-loss problem, which is why ADR-0102 saw
identical verdicts with the Observer on and off: its cost cancels its benefit.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0108-observer-blocks-the-ringbuf-consumer.md"
BPF = ROOT / "bpftools/process/process.bpf.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_bpf_source_records_the_cause() -> None:
    """The capacity exists because of the Observer stall; ADR-0168 raised it to
    128 MiB after ten captures showed zero drops at that size."""
    source = _text(BPF)
    assert "512 * 1024 * 1024" in source
    assert "Observer LLM call" in source


def test_adr_records_the_single_cause() -> None:
    text = _text(ADR)
    assert "ringbuf_full_dropped" in text
    assert "27,278" in text


def test_adr_distinguishes_aggregation_loss_from_event_loss() -> None:
    """`aggregation_table_full` does not drop events; the ringbuf does."""
    text = _text(ADR)
    assert "只丢聚合、不丢事件" in text


def test_adr_reframes_latency_as_data_loss() -> None:
    text = _text(ADR)
    assert "不只是延迟问题" in text
    assert "数据丢失" in text


def test_adr_names_the_unverified_link() -> None:
    """The causal chain hinges on Observer-off not losing events."""
    text = _text(ADR)
    assert "验证 Observer OFF 时不丢包" in text
