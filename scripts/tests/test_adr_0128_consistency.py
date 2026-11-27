# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0128: byte semantics need an allow-list, not a deny-list.

ADR-0127 gated byte semantics by excluding the open family. That only covers cases
already thought of: a `FileRead` derived from `mmap` would report the mapping
address as a byte count — a fabricated transfer of tens of terabytes.

The gate is now an allow-list of known byte-carrying syscalls, so an unknown one
reports 0. In an evidence system, understating is safe; fabricating is not.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0128-byte-semantics-need-an-allow-list.md"
ADAPTER = ROOT / "collector/src/responsibility/wam/collector_adapter.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_gate_is_an_allow_list() -> None:
    """ADR-0130 moved the allow-list to `Action::byte_count`."""
    source = _text(ROOT / "collector/src/responsibility/types/evidence_types.rs")
    start = source.index("pub fn byte_count(&self) -> u64")
    body = source[start : start + 900]
    assert "byte_carrying" in body
    for syscall in ('"read"', '"pread64"', '"write"', '"sendto"'):
        assert syscall in body, f"{syscall} must be in the allow-list"


def test_the_fail_closed_test_exists() -> None:
    source = _text(ADAPTER)
    assert "an_unknown_syscall_reports_no_bytes" in source
    start = source.index("fn an_unknown_syscall_reports_no_bytes")
    body = source[start : start + 1800]
    for syscall in ("mmap", "sendfile", "splice", "copy_file_range"):
        assert syscall in body


def test_adr_records_the_mmap_danger() -> None:
    text = _text(ADR)
    assert "mmap" in text
    assert "映射地址" in text


def test_adr_records_the_whitelist_cost() -> None:
    """A missed byte-carrying syscall understates, which is the accepted trade."""
    text = _text(ADR)
    assert "漏掉真字节数而非伪造" in text


def test_adr_states_the_fail_closed_principle() -> None:
    text = _text(ADR)
    assert "fail-closed" in text
