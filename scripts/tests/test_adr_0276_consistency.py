# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0276: the last "duplicate" group was two real writes, and action_id is a primary key.

Checking the one FileWrite group ADR-0274 left unexamined showed two distinct `action_id`s at
the same pid and nanosecond — two real writes, not a duplicate record.

That exposed a flaw in my detection: `group by pid, timestamp_ns, args having count(*) > 1`
cannot tell "one action recorded twice" from "two different actions that coincide". And
`schema.rs:212` declares `action_id TEXT PRIMARY KEY`, so the first case is physically
impossible.

So ADR-0273's phrase "every EXEC was recorded twice" is imprecise: it is one EXEC event
recorded as two actions with different ids — one with `full_command`, one with bare `comm`. The
fix is still right, because two semantically different actions for one event is exactly what
confused the command-line rules.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCHEMA = ROOT / "collector/src/responsibility/persistence/schema.rs"
ADR = ROOT / "docs" / "adr" / "0276-the-last-duplicate-group-was-real.md"
ADR_0273 = ROOT / "docs" / "adr" / "0273-every-exec-was-recorded-twice.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_action_id_is_a_primary_key() -> None:
    assert "action_id               TEXT PRIMARY KEY," in _text(SCHEMA)


def test_adr_records_the_detection_flaw() -> None:
    text = _text(ADR)
    assert "无法区分" in text
    assert "action_id` 是区分二者的唯一可靠字段" in text


def test_the_earlier_adr_carries_the_correction() -> None:
    text = _text(ADR_0273)
    assert "ADR-0276" in text
    assert "措辞更正" in text
