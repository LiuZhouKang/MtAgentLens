# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0289: the null alert id is now gated.

ADR-0288 established that the API serves `{"decision":"Uncertain","alert_id":null}` for the 9
captures with no alert row, but nothing tested it: both existing verdict tests insert a
`final_alert_id`.

The new test asserts `verdict["alert_id"].is_null()`. Counter-proof: replacing the implementation
with `unwrap_or_default()` — turning null into `""` — makes it fail with
`a missing alert id must be null, not absent: {"alert_id":"" ...}`, so the test checks what it
claims. The distinction matters because a frontend testing `alert_id !== null` would treat `""`
as present and fetch a nonexistent alert.

The other three `unwrap_or_default()` calls in web.rs are serialization and UTF-8 fallbacks, not
null semantics.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WEB = ROOT / "collector/src/server/web.rs"
ADR = ROOT / "docs" / "adr" / "0289-the-null-alert-id-is-now-gated.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_test_exists() -> None:
    assert "fn final_verdict_is_served_when_there_is_no_alert_id" in _text(WEB)


def test_the_alert_id_stays_optional() -> None:
    source = _text(WEB)
    assert '"alert_id": row.get::<_, Option<String>>(3).ok()?,' in source


def test_adr_records_the_counter_proof() -> None:
    text = _text(ADR)
    assert "反证有效" in text
    assert 'must be null, not absent' in text


def test_adr_records_the_other_three_usages() -> None:
    text = _text(ADR)
    assert "3408" in text and "3855" in text and "4456" in text
