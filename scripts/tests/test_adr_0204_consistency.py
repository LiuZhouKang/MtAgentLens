# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0204: close events cost 20.7%, not 51.7%, and cut mis-association to 8.7%.

ADR-0194 rejected close events based on `strace -c` on `cat`, which put close at 51.7% of
syscalls. Re-measured on a clean baseline (a stray `-m 0` capture was holding 98.6% CPU),
the real cost is +20.7% events with zero drops at 512 MiB.

With close invalidating the map, path attachment is restored: correlation is 96.5% and
FileWrite mis-association falls from 23% to 8.7% — improved but not eliminated. Four of 46
writes still land on unwritable paths; the cause is not yet known.

ADR-0203 chose zero paths over wrong paths; this ADR reverses that because attribution
needs the path, and an 8.7% error rate is filterable downstream by a writability check.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0204-close-events-cost-21-percent-and-cut-misassociation.md"
H = ROOT / "bpftools/process/process.h"
BPF = ROOT / "bpftools/process/process.bpf.c"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_close_op_exists_and_is_hooked() -> None:
    assert "FILE_OP_CLOSE = 6," in _text(H)
    assert "__NR_close" in _text(BPF)


def test_the_invalidation_exists() -> None:
    assert "pub fn forget_fd" in _text(BUFFER)


def test_close_invalidates_and_reads_resolve() -> None:
    source = _text(ROUTING)
    assert "buffer.forget_fd(" in source
    assert "buffer.path_for_fd(" in source


def test_adr_records_the_corrected_cost() -> None:
    text = _text(ADR)
    assert "+20.7%" in text
    assert "51.7%" in text


def test_adr_keeps_the_residual_error_open() -> None:
    text = _text(ADR)
    assert "8.7%" in text
    assert "没有归零" in text


def test_adr_flags_the_action_drop() -> None:
    """actions fell 64%; if close events crowd the buffer that is a net loss."""
    text = _text(ADR)
    assert "挤占" in text
