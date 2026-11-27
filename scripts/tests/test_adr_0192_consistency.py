# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0192: the modified-ctx limit is scoped to the main tracepoint.

ADR-0191 fixed `enter_syscall` but left the limit's scope unknown. `trace_unlinkat`
carries a comment saying a *constant* argument index is fine and only
`ctx + variable_offset` is rejected.

Injecting a map lookup into `trace_unlinkat` loads successfully, so inline helpers can
be extended freely. The difference is register allocation: inside `__always_inline`
helpers the argument index is a compile-time constant, while `enter_syscall`'s `switch`
makes the compiler hold ctx in a register and add an offset.

That means ADR-0190's content-read hook can live in `trace_read`/`trace_write` inline
helpers without hitting the limit.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0192-the-modified-ctx-limit-is-scoped-to-the-main-tracepoint.md"
BPF = ROOT / "bpftools/process/process.bpf.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_diagnostic_was_removed() -> None:
    source = _text(BPF)
    assert "0xdeadbeefULL" not in source


def test_the_constant_index_comment_survives() -> None:
    """It is the code-level statement of the rule this ADR verified."""
    source = _text(BPF)
    assert "constant argument index" in source
    assert "ctx + variable_offset" in source


def test_both_hot_entries_capture_before_map_work() -> None:
    source = _text(BPF)
    enter = source[source.index('SEC("tp/raw_syscalls/sys_enter")') :][:1200]
    assert "int syscall_id = (int)ctx->id;" in enter
    exit_ = source[source.index('SEC("tp/raw_syscalls/sys_exit")') :][:900]
    assert "long syscall_ret = ctx->ret;" in exit_


def test_adr_records_the_scope_table() -> None:
    text = _text(ADR)
    assert "可自由插入 map 操作" in text
    assert "trace_unlinkat" in text
