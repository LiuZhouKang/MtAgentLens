# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0129: attribution also fabricated read witnesses.

`claims/attribution.rs` accepted any `FileRead` with `syscall_ret > 0` as proof the
file was read — but a `FileRead` derived from `openat` carries a **file descriptor**
there, so "fd 7 > 0" made an open look like a completed read.

This is the same defect ADR-0127 fixed in the WAM adapter: one semantic, two
modules, only one repaired. It is the sixth instance of that pattern.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0129-attribution-also-fabricated-read-witnesses.md"
ATTRIBUTION = ROOT / "collector/src/responsibility/claims/attribution.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_shared_predicate_exists() -> None:
    source = _text(ATTRIBUTION)
    assert "fn is_byte_witness(action: &Action) -> bool" in source


def test_both_call_sites_use_it() -> None:
    source = _text(ATTRIBUTION)
    assert source.count("!is_byte_witness(action)") >= 2, (
        "the read and write witness checks must both use the predicate"
    )
    assert "syscall_ret.unwrap_or(0) <= 0" not in source, (
        "the raw fd-as-bytes comparison must be gone"
    )


def test_a_test_covers_the_fd_case() -> None:
    source = _text(ATTRIBUTION)
    assert "a_read_witness_requires_a_byte_carrying_syscall" in source


def test_adr_names_it_the_sixth_occurrence() -> None:
    text = _text(ADR)
    assert "第六次" in text


def test_adr_names_the_duplication_as_the_next_step() -> None:
    """Two modules now hold the same allow-list."""
    text = _text(ADR)
    assert "消除重复" in text
