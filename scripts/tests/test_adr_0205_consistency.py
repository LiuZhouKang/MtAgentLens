# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0205: dup2 descriptors were unattributed.

ADR-0204 left 8.7% of FileWrite actions on unwritable paths. Measuring descriptor
operations showed dup2 at 13.4% of them (16 of 135) while close_range was never used — so
dup2, not close_range, was the gap.

`dup2(old, new)` makes `new` refer to the same file. It was not hooked at all, so the new
descriptor had no mapping (a missed association) and any previous entry for that number
lingered (a wrong one). `trace_dup` now emits FILE_DUP with the source in `fd` and the
target in `flags`, and `alias_fd` copies the source's path onto the target — or drops the
target when the source is unknown, because dup2 overwrote whatever it referred to.

Measured: FileWrite 46 -> 117 (dup2 descriptors now resolve), mis-association 8.7% -> 3.4%.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0205-dup2-descriptors-were-unattributed.md"
H = ROOT / "bpftools/process/process.h"
BPF = ROOT / "bpftools/process/process.bpf.c"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_dup_op_and_hooks_exist() -> None:
    assert "FILE_OP_DUP = 7," in _text(H)
    source = _text(BPF)
    assert "trace_dup(" in source
    assert "__NR_dup2" in source
    assert "__NR_dup3" in source


def test_the_alias_helper_exists() -> None:
    assert "pub fn alias_fd" in _text(BUFFER)


def test_routing_aliases_on_dup() -> None:
    source = _text(ROUTING)
    assert "buffer.alias_fd(" in source
    assert '"FILE_DUP"' in source


def test_adr_records_the_measurement() -> None:
    text = _text(ADR)
    assert "13.4%" in text
    assert "3.4%" in text


def test_adr_keeps_the_flags_field_debt_open() -> None:
    """The target descriptor rides in `flags`, which contradicts the field name."""
    text = _text(ADR)
    assert "技术债" in text
    assert "与字段名矛盾" in text
