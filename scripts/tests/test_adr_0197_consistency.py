# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0197: the descriptor reaches the action layer.

ADR-0196 found that `FileRead`/`FileWrite` actions carried no `fd`, so nothing downstream
could filter stdio or resolve a path. The descriptor now lives on `Action`, with schema
v10 adding the column, the writer inserting it, the reader selecting it, and routing
copying it from the event.

Measured over 20,000 content-I/O actions: fd 1 (stdout) 13,572, fd 2 (stderr) 804, so
71.9% of the volume is standard streams — confirming ADR-0196's suspicion that the 1.25M
`FileWrite` rows were mostly stdout.

A first attempt inserted `fd` between the timestamp and the outcome columns and broke
four persistence tests with `InvalidColumnType(9, "outcome", Text)`; the column is now
appended last so existing indices are unchanged.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0197-fd-reaches-the-action-layer.md"
TYPES = ROOT / "collector/src/responsibility/types/evidence_types.rs"
SCHEMA = ROOT / "collector/src/responsibility/persistence/schema.rs"
READER = ROOT / "collector/src/responsibility/persistence/reader.rs"
WRITER = ROOT / "collector/src/responsibility/persistence/writer.rs"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_action_carries_a_descriptor() -> None:
    source = _text(TYPES)
    assert "pub fd: Option<i32>," in source
    assert "skip_serializing_if" in source


def test_the_schema_is_v10_with_the_column() -> None:
    source = _text(SCHEMA)
    assert "pub const LATEST_SCHEMA_VERSION: i64 = 10;" in source
    assert "ALTER TABLE actions ADD COLUMN fd INTEGER;" in source


def test_the_round_trip_is_complete() -> None:
    assert "fd" in _text(WRITER)
    reader = _text(READER)
    assert "column_exists(&self.conn, \"actions\", \"fd\")" in reader


def test_routing_copies_it_from_the_event() -> None:
    source = _text(ROUTING)
    assert 'action.fd = event' in source


def test_adr_records_the_measured_distribution() -> None:
    text = _text(ADR)
    assert "71.9%" in text
    assert "13,572" in text


def test_adr_records_the_index_lesson() -> None:
    text = _text(ADR)
    assert "InvalidColumnType" in text
