# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0234: the "23 checks" count in `quality_status` is accurate.

After ADR-0221/0222 found two stale figures, entry 26's claim needed the same treatment.
Counting the distinct field names read inside `quality_status` gives exactly 23, so the
number holds.

Across four audited entries: two were stale (ring buffer size, schema version) and two were
accurate (correlation rate, field count). The pattern is that figures tied to a
configuration value drift with the code, while figures describing a structural count stay
put.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs" / "capabilities.json"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def _quality_status_body() -> str:
    source = _text(CHECKPOINT)
    start = source.index("pub fn quality_status")
    end = source.index("\n}\n", start)
    return source[start:end]


def test_the_field_count_matches_the_claim() -> None:
    fields = set(re.findall(r'get\("([a-z_]+)"\)', _quality_status_body()))
    assert len(fields) == 23, f"entry 26 says 23 fields, found {len(fields)}: {sorted(fields)}"


def test_the_entry_still_states_the_number() -> None:
    caps = json.loads(_text(CAPS))
    assert "**23**" in caps["known_limitations"][26]


def test_adr_records_the_audit_result() -> None:
    text = _text(ROOT / "docs" / "adr" / "0234-the-23-field-check-count-is-accurate.md")
    assert "恰好 23 个" in text
    assert "2 条过时、2 条准确" in text
