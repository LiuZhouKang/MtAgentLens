# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0136: drops are a throughput ceiling, not a stall.

Five fresh captures of the same scenario:

| lost   | handle_calls | rate      | handle_max |
|--------|--------------|-----------|------------|
| 13,831 | 546,023      | 5,250/s   | 0.22 s     |
| 19,714 | 539,348      | 5,340/s   | 0.19 s     |
| 13,859 | 438,352      | 4,384/s   | 1.96 s     |
| **0**  | 355,879      | **3,595/s** | 0.23 s   |
| 15,599 | 535,117      | 5,246/s   | 1.77 s     |

Drop volume does not track the stall (`handle_max`); it tracks the steady-state
rate. ADR-0122 attributed drops to a single long stall — this refutes that.

The mechanism is libbpf's `BPF_RINGBUF_BUSY_BIT` early exit: when the producer is
mid-write the consumer bails out and returns to `epoll_wait`, so each poll round
consumes only the batch that happened to be committed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0136-drops-are-a-throughput-ceiling-not-a-stall.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_rate_correlation() -> None:
    text = _text(ADR)
    assert "3,595" in text
    assert "5,340" in text


def test_adr_refutes_the_stall_attribution() -> None:
    text = _text(ADR)
    assert "停顿与丢包量不相关" in text


def test_adr_names_the_libbpf_mechanism() -> None:
    text = _text(ADR)
    assert "BUSY_BIT" in text
    assert "epoll_wait" in text


def test_adr_states_it_is_not_our_bug() -> None:
    text = _text(ADR)
    assert "不是本项目的 bug" in text
