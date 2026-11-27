# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0223: pre-v10 databases still load — the claim is now tested.

ADR-0197 said the reader guards `actions.fd` with `column_exists`, so a v9 file stays
readable with `fd: None`. That was inferred from the code, never tested. If the guard
regressed, every archived run would become unreadable — silent total loss of history.

The test rebuilds `actions` in its v9 shape, opens it with `PersistenceReader::open`, and
asserts the descriptor reads as `None`. It passes, so the claim holds — and it also proves
`open_responsibility_db_read_only` accepts a v9 file rather than rejecting it on version.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
READER = ROOT / "collector/src/responsibility/persistence/reader.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_compatibility_test_exists() -> None:
    source = _text(READER)
    assert "fn reading_a_pre_v10_database_yields_no_descriptor" in source


def test_it_asserts_the_descriptor_is_absent() -> None:
    source = _text(READER)
    start = source.index("fn reading_a_pre_v10_database_yields_no_descriptor")
    body = source[start : start + 2600]
    assert "actions[0].fd, None" in body
    assert "CREATE TABLE actions" in body


def test_adr_records_the_untested_claim() -> None:
    text = _text(ROOT / "docs" / "adr" / "0223-pre-v10-databases-still-load.md")
    assert "没有测试" in text
    assert "静默的、彻底的历史丢失" in text
