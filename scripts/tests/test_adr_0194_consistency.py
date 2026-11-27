# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0194: fd correlation does not need close events — EBADF closes the window.

ADR-0193 concluded close events were required for correct fd correlation. Measured,
`close` is 51.7% of all syscalls, so hooking it would raise the event rate far more than
read+write (29.1%).

It is unnecessary. User space keeps `(pid, fd) -> path` and overwrites on a new open. The
only risky window is between a close and the next open of the same fd number, and a read
there returns EBADF (`syscall_ret < 0`), which the action layer already refuses to turn
into a FileRead/FileWrite. Every failure mode is therefore "cannot correlate" (conservative)
rather than "correlates wrongly" (dangerous).
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0194-close-events-are-unnecessary-for-fd-correlation.md"
BPF = ROOT / "bpftools/process/process.bpf.c"
H = ROOT / "bpftools/process/process.h"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_close_hook_was_added_later() -> None:
    """This ADR argued close was unnecessary; ADR-0204 re-measured the cost at +20.7%
    (not 51.7%) and added it, which cut mis-association from 23% to 8.7%."""
    assert "__NR_close" in _text(BPF)
    assert "FILE_OP_CLOSE" in _text(H)


def test_adr_records_the_close_frequency() -> None:
    text = _text(ADR)
    assert "51.7%" in text
    assert "154" in text


def test_adr_records_the_ebadf_argument() -> None:
    text = _text(ADR)
    assert "EBADF" in text
    assert "窗口是空的" in text


def test_adr_keeps_the_dup_gap_open() -> None:
    text = _text(ADR)
    assert "dup" in text
    assert "保守" in text
