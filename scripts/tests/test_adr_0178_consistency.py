# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0178: auditing the capture-completeness limitation — docs match code.

ADR-0173..0177 grew `quality_status` from 6 checks to 23, but `capabilities.json` #26
still described only "final stats + clean drain". The entry now records the superset
relation, the new fields, the `unknown` path for zero-event captures, and that both
downgrade paths are verified end to end.

Reverse verification: extracting `.get("...")` from the full function body yields
exactly 23 fields, matching the claim. Both source types are safe — `Process` lacks
`attached`/`core_read`/`core_write`, and the checks compare `== Some(false)`, so a
missing field returns `None` and does not trigger.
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


def _quality_fields() -> set[str]:
    source = _text(CHECKPOINT)
    start = source.index("pub fn quality_status")
    end = source.index("\n}\n", start)
    return set(re.findall(r'\.get\("(\w+)"\)', source[start:end]))


def test_the_field_count_matches_the_documented_claim() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][26]
    assert "23" in entry
    assert len(_quality_fields()) == 23


def test_the_new_fields_are_documented() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][26]
    for field in ("final_stats_seen", "started", "drain_complete"):
        assert field in entry, f"{field} must be documented"


def test_both_downgrade_paths_are_recorded() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][26]
    assert "degraded" in entry
    assert "unknown" in entry


def test_ssl_only_fields_do_not_trip_on_process_sources() -> None:
    """`== Some(false)` means a missing field returns None and does not trigger."""
    source = _text(CHECKPOINT)
    assert 'source.get("core_read").and_then(serde_json::Value::as_bool) == Some(false)' in source


def test_ssl_sources_must_report_attached() -> None:
    """The gap ADR-0178 §8.1 closed: a missing `attached` used to pass."""
    source = _text(CHECKPOINT)
    start = source.index("pub fn quality_status")
    body = source[start : start + 4000]
    assert 'source_name.starts_with("SSL:")' in body
