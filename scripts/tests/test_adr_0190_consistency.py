# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0190: the content-read hook is feasible but unproven — assessed, not implemented.

ADR-0167 measured `FileRead : FileOpen = 1 : 518`, the gap that blocks
`credential_theft` detection. The minimal fix needs no fd→path map (which failed in
ADR-0125): just record the byte count from `read`/`write` in `sys_exit`, since
`action_classifier.rs` already maps those syscalls to FileRead/FileWrite.

The cost, from ADR-0171's measurements: `read` + `write` are 29.1% of syscalls, so the
100 ms peak rises from 78,360/s to ~101,084/s, where 128 MiB buffers only 1.90 s — below
the 1.96 s stall already observed in ADR-0136. 512 MiB would give 7.6 s.

But the blocking unknown is ADR-0172: adding a `PERCPU_ARRAY` counter that changed no
behaviour still made `enter_syscall` fail to load with `-EACCES`, cause unknown. Until
that is understood, any BPF structural change risks repeating it.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0190-the-content-read-hook-is-feasible-but-unproven.md"
BPF = ROOT / "bpftools/process/process.bpf.c"
H = ROOT / "bpftools/process/process.h"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_hook_was_added_later() -> None:
    """This ADR concluded "do not implement yet"; ADR-0195 satisfied its
    prerequisites and implemented it. The assessment record stays."""
    source = _text(BPF)
    assert "FILE_OP_READ" in source
    assert "__NR_read" in source


def test_the_enum_gained_the_two_values() -> None:
    header = _text(H)
    assert "FILE_OP_RENAME = 3," in header
    assert "FILE_OP_READ = 4," in header


def test_adr_records_the_blocking_unknown() -> None:
    text = _text(ADR)
    assert "EACCES" in text
    assert "1.90" in text and "1.96" in text


def test_adr_records_the_prerequisites() -> None:
    text = _text(ADR)
    assert "三个前置条件" in text
    assert "未查" in text
