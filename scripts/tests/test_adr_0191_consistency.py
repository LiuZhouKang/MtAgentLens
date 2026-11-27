# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0191: a modified ctx pointer blocked every BPF extension.

ADR-0172 could not explain why a pure counter broke `enter_syscall` loading with
`-EACCES`. Three isolation experiments settled it:

1. declaring an unused PERCPU_ARRAY map — loads fine
2. one `bpf_map_lookup_elem` inside `enter_syscall` — `-EACCES`
3. capturing `ctx->id` first, then the same lookup — loads fine

The verifier log names the reason: `dereference of modified ctx ptr R1 off=8
disallowed`. Inserting code changed register allocation so the later `ctx->id` load
became `r1 = r6 + 8`, which the verifier forbids. `-EACCES` is a misleading code — it
reads as a permissions problem, so ADR-0172 looked at capabilities instead.

Reading the id first keeps the pointer pristine and makes the tracepoint extensible,
which is what ADR-0190 needed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0191-the-modified-ctx-pointer-blocked-every-bpf-extension.md"
BPF = ROOT / "bpftools/process/process.bpf.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_id_is_captured_first() -> None:
    source = _text(BPF)
    start = source.index('SEC("tp/raw_syscalls/sys_enter")')
    body = source[start : start + 1200]
    assert "int syscall_id = (int)ctx->id;" in body
    # The switch must use the local, not ctx.
    assert "switch (syscall_id)" in body


def test_complete_syscall_captures_ret_first() -> None:
    """Same fragility as `enter_syscall`, hardened preemptively (ADR-0191 §8.1)."""
    source = _text(BPF)
    start = source.index('SEC("tp/raw_syscalls/sys_exit")')
    body = source[start : start + 900]
    assert "long syscall_ret = ctx->ret;" in body
    # The map work must come after the capture.
    assert body.index("long syscall_ret = ctx->ret;") < body.index("bpf_map_lookup_elem")
    # And the event must use the local.
    assert "e->syscall_ret = syscall_ret;" in source


def test_no_diagnostic_map_remains() -> None:
    source = _text(BPF)
    assert "diag_probe_map" not in source


def test_adr_records_the_verifier_message() -> None:
    text = _text(ADR)
    assert "dereference of modified ctx ptr" in text


def test_adr_records_the_misleading_error_code() -> None:
    text = _text(ADR)
    assert "误导性的错误码" in text
