# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0303: two ADR numbers were used twice.

Checking index completeness showed 304 ADR files but 300 index rows: four ADRs (0027, 0111, 0113,
0114) had no row, and two numbers (0123, 0240) each named two different files. The 0240 collision
was introduced this session.

Handling: the four missing rows and the two orphan rows are added (the latter marked "(同号)"),
so every file is indexed. Renumbering is declined because `ADR-0240` is referenced in 7+ places
and one reference in ADR-0239 is ambiguous between the two files. A uniqueness gate allowlists
these two historical collisions so any new duplicate fails.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0303-two-adr-numbers-were-used-twice.md"
GATE = ROOT / "scripts/tests/test_adr_numbers_unique.py"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_both_collisions() -> None:
    text = _text(ADR)
    assert "0123" in text and "0240" in text
    assert "本会话造成的" in text


def test_adr_records_the_four_missing_index_rows() -> None:
    text = _text(ADR)
    for adr in ("0027", "0111", "0113", "0114"):
        assert adr in text


def test_the_gate_allowlist_is_now_empty() -> None:
    """The two collisions were resolved by renumbering the orphans to 0304/0305."""
    source = _text(GATE)
    assert "KNOWN_DUPLICATES: set[str] = set()" in source


def test_adr_records_the_renumbering() -> None:
    text = _text(ADR)
    assert "0304" in text and "0305" in text
    assert "碰撞清零" in text
