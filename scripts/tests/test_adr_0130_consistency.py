# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0130: one byte-count definition.

The judgement "is this syscall return a byte count" was implemented three times —
WAM adapter (ADR-0127/0128) and attribution twice (ADR-0129) — and each copy
drifted. It now lives on `Action::byte_count()` and every call site delegates.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TYPES = ROOT / "collector/src/responsibility/types/evidence_types.rs"
ADAPTER = ROOT / "collector/src/responsibility/wam/collector_adapter.rs"
ATTRIBUTION = ROOT / "collector/src/responsibility/claims/attribution.rs"
ADR = ROOT / "docs" / "adr" / "0130-one-byte-count-definition.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_single_definition_exists() -> None:
    source = _text(TYPES)
    assert "pub fn byte_count(&self) -> u64" in source
    start = source.index("pub fn byte_count(&self) -> u64")
    body = source[start : start + 900]
    assert '"pread64"' in body
    assert "byte_carrying" in body


def test_the_allow_list_has_exactly_one_copy() -> None:
    """Only `types` may enumerate byte-carrying syscalls.

    The test modules legitimately name syscalls to exercise the predicate, so the
    check stops at `mod tests`.
    """
    for path in (ADAPTER, ATTRIBUTION):
        source = _text(path)
        implementation = source.split("mod tests")[0]
        assert '"pread64"' not in implementation, (
            f"{path} must delegate, not duplicate the allow-list"
        )


def test_both_call_sites_delegate() -> None:
    adapter = _text(ADAPTER)
    assert "action.byte_count()" in adapter
    attribution = _text(ATTRIBUTION)
    assert "action.byte_count() > 0" in attribution


def test_adr_records_the_four_round_chain() -> None:
    text = _text(ADR)
    assert "0127" in text and "0130" in text
    assert "四轮" in text or "4" in text
