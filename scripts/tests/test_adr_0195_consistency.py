# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0195: content I/O hooks are implemented in the BPF side.

ADR-0124 measured `FileRead : FileOpen = 1 : 518` — content reads were almost never
captured. After five rounds of assessment (0190-0194) the BPF half is in place:

- ringbuf 128 MiB -> 512 MiB
- `FILE_OP_READ`/`FILE_OP_WRITE` enum values
- `trace_io` records the descriptor and byte count, no path
- `read`/`pread64`/`write`/`pwrite64` wired into `enter_syscall`
- the open-only filter in the C main loop now lets READ/WRITE through

Measured: `{"event":"FILE_READ","fd":3,...,"syscall_ret":832}`.

The event rate rose 90% (170,548 -> 324,902 handle_calls) — far above the 29% ADR-0171
estimated from `strace -c` on `cat`, because real workloads read and write much more.
512 MiB still shows zero drops.

The Rust side does not yet recognise the new event types, so the 1:518 ratio is unchanged
until it does.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0195-content-io-hooks-are-implemented-in-bpf.md"
BPF = ROOT / "bpftools/process/process.bpf.c"
H = ROOT / "bpftools/process/process.h"
JSON_H = ROOT / "bpftools/process/process_json.h"
C_SIDE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_ringbuf_is_512_mib() -> None:
    assert "__uint(max_entries, 512 * 1024 * 1024);" in _text(BPF)


def test_the_enum_has_read_and_write() -> None:
    header = _text(H)
    assert "FILE_OP_READ = 4," in header
    assert "FILE_OP_WRITE = 5," in header


def test_trace_io_exists_and_is_wired() -> None:
    source = _text(BPF)
    assert "static __always_inline int trace_io(" in source
    for nr in ("__NR_read", "__NR_pread64", "__NR_write", "__NR_pwrite64"):
        assert nr in source


def test_the_open_only_filter_allows_read_write() -> None:
    source = _text(C_SIDE)
    assert "e->file_op.op != FILE_OP_READ" in source
    assert "e->file_op.op != FILE_OP_WRITE" in source


def test_the_event_names_are_emitted() -> None:
    source = _text(JSON_H)
    assert '"FILE_READ"' in source
    assert '"FILE_WRITE"' in source


def test_adr_records_the_measured_cost() -> None:
    text = _text(ADR)
    assert "324,902" in text
    assert "+90%" in text


def test_adr_keeps_the_rust_side_open() -> None:
    text = _text(ADR)
    assert "Rust 侧尚未接线" in text
