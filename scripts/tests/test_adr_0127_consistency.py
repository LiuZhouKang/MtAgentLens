# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0127: a file descriptor is not a byte count.

`action_bytes` classified byte semantics by action type alone. A `FileRead` can come
from a real `read(2)` (syscall_ret = bytes) or from an `openat(2)` opened read-only
(syscall_ret = **fd**) — so "fd 7" became "7 bytes read", a fabricated witness that
would advance a claim to `OsAccepted` on an effect never observed.

Gating on `syscall_name` alone broke six tests: an open-derived `FileRead` then had
neither bytes nor `object_witness`, so the WAM stage machine refused it. The fd *is*
an object witness, so that predicate was extended too.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0127-an-fd-is-not-a-byte-count.md"
ADAPTER = ROOT / "collector/src/responsibility/wam/collector_adapter.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_bytes_are_gated_on_the_syscall_name() -> None:
    """ADR-0128/0130: the gate is an allow-list in `Action::byte_count`."""
    source = _text(ROOT / "collector/src/responsibility/types/evidence_types.rs")
    start = source.index("pub fn byte_count(&self) -> u64")
    body = source[start : start + 900]
    assert "byte_carrying" in body
    assert "return 0;" in body


def test_an_open_derived_read_is_an_object_witness() -> None:
    source = _text(ADAPTER)
    start = source.index("fn action_object_witness(action: &Action)")
    body = source[start : start + 1200]
    assert "by_open_derived_read" in body


def test_both_are_covered_by_a_test() -> None:
    source = _text(ADAPTER)
    assert "an_openat_derived_read_does_not_report_bytes" in source


def test_adr_records_the_second_correction() -> None:
    """The first fix broke six tests; the object-witness half was required."""
    text = _text(ADR)
    assert "6 个测试失败" in text
    assert "对象见证" in text


def test_adr_states_the_historical_data_caveat() -> None:
    """Rows without syscall_name still fall through to the fd-as-bytes path."""
    text = _text(ADR)
    assert "历史数据仍可能带伪造字节数" in text
