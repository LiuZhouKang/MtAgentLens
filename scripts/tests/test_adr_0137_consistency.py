# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0137: consume-first draining measured worse — rejected.

ADR-0136 derived from libbpf source that `ringbuf_process_ring` bails out on a
`BPF_RINGBUF_BUSY_BIT` sample, so a `poll`-only loop pays an `epoll_wait` per round.
The obvious fix — drain with `consume` first — measured *worse*: 20k-25k drops in 3
of 5 captures versus 13k-20k in 4 of 5.

That is the fifth performance change derived from plausible reasoning and refuted by
measurement (after ADR-0104, 0113, 0123, 0125). The drops are now a documented
limitation rather than an optimisation target.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0137-consume-first-draining-measured-worse.md"
CAPS = ROOT / "docs" / "capabilities.json"
SOURCE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_loop_is_poll_only_again() -> None:
    source = _text(SOURCE)
    start = source.index("/* Process events.")
    body = source[start : start + 1400]
    assert "ring_buffer__poll(rb, 100" in body
    # The only `consume` left must be the shutdown drain, not the hot loop.
    hot_loop = body.split("while (!exiting)")[1].split("\n\t}")[0]
    assert "ring_buffer__consume(rb);" not in hot_loop


def test_adr_records_the_regression() -> None:
    text = _text(ADR)
    assert "20k–25k" in text or "20k-25k" in text
    assert "更差" in text


def test_adr_records_the_five_failures() -> None:
    text = _text(ADR)
    for adr in ("0104", "0113", "0123", "0125", "0137"):
        assert adr in text


def test_the_drops_are_a_documented_limitation() -> None:
    """ADR-0168 mitigated it with a 128 MiB ringbuf; the mechanism note stays."""
    caps = json.loads(_text(CAPS))
    matching = [e for e in caps["known_limitations"] if "BUSY_BIT" in e]
    assert matching, "the ringbuf drop mechanism must be a known limitation"
    entry = matching[0]
    assert "ADR-0137" in entry
    assert "ADR-0168" in entry, "the mitigation must be recorded"
    assert "0/10" in entry or "零丢包" in entry
