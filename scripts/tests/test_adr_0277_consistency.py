# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0277: the duplicate hunt was a false alarm, though the fix still helps.

Scanning all 200 captures with the correct key — `group by action_id` — found zero duplicate
groups. `schema.rs:212` declares `action_id TEXT PRIMARY KEY`, so duplicate rows are physically
impossible. The criterion I used instead (`group by pid, timestamp_ns, args`) treats two
different actions that coincide as duplicates.

So three of the five ADRs in this arc rest on false positives:
- ADR-0272 "arguments lost in 94% of EXECs" — the denominator included the second, bare-`comm`
  action; argument capture is actually 100%.
- ADR-0273 "every EXEC recorded twice" — the fix is right (one EXEC produced two semantically
  different actions, which confuses the command-line rules) but it is not a duplicate row.
- ADR-0274 "FileOpen duplicates were a side effect" — those 9,518 groups are ordinary
  same-nanosecond `/proc` opens, and the before/after comparison used captures under different
  load.

The lesson: check the table's primary key before doing any aggregation.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0277-the-duplicate-hunt-was-a-false-alarm.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_zero_real_duplicates() -> None:
    text = _text(ADR)
    assert "0 组真重复" in text
    assert "200 个采集" in text


def test_adr_retracts_three_conclusions() -> None:
    text = _text(ADR)
    assert "5 条里 3 条错" in text


def test_adr_keeps_the_fix() -> None:
    text = _text(ADR)
    assert "修复是对的，只是我对它的描述错了" in text


def test_adr_states_the_lesson() -> None:
    text = _text(ADR)
    assert "先验证唯一性" in text
    assert "跳过了第 1 步" in text


def test_the_superseded_adrs_carry_corrections() -> None:
    for name, marker in (
        ("0272-command-lines-lose-their-arguments-most-of-the-time.md", "核心结论错误"),
        ("0274-the-file-open-duplicates-were-also-caused-by-the-exec-bug.md", "核心结论错误"),
    ):
        assert marker in _text(ROOT / "docs" / "adr" / name), f"{name} lacks the correction"
