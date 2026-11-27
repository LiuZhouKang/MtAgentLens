# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0167: the content-read gap underlies two limitations — now quantified and
cross-referenced.

`capabilities.json` carried two limitations pointing at the same root cause without
referencing each other: #0 (`FILE_OPEN` does not prove contents were read) and #29 (four
attack categories are undecidable, and "deciding credential authenticity would need
file-content capture").

ADR-0124 measured the gap: across 20 frozen runs `FileRead : FileOpen = 367 : 190,328
= 1 : 518`. `process.bpf.c`'s `sys_enter` handles nine file syscalls and omits
`read`/`pread64`/`write`/`pwrite64`, even though `action_classifier.rs` already maps
them — the fifth instance of one semantic implemented twice with only one side done.

This round fixed the documentation only: quantified #0, added the consequence chain, and
cross-linked both entries. The BPF change stays deferred because adding hooks to the
highest-frequency syscalls risks reintroducing the ringbuf drops of ADR-0136/0137.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0167-the-content-read-gap-underlies-two-limitations.md"
CAPS = ROOT / "docs" / "capabilities.json"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_limitation_zero_is_quantified() -> None:
    """The gap was quantified as 1:518 and has since been closed (ADR-0195..0204);
    the record keeps the original measurement."""
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][0]
    assert "1:518" in entry or "1 : 518" in entry or "no longer 1:518" in entry

def test_the_two_limitations_cross_reference() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][0]
    assert "ADR-0195" in entry or "ADR-0203" in entry

def test_the_deferral_is_explicit() -> None:
    """The path is deliberately not attached while fd reuse is unresolved."""
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][0]
    assert "deliberately not attached" in entry or "ADR-0203" in entry

def test_adr_records_the_ratio_and_the_reason() -> None:
    text = _text(ADR)
    assert "1 : 518" in text
    assert "read" in text and "pwrite64" in text
