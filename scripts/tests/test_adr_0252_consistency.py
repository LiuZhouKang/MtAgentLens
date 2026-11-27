# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0252: the container limitation is a start-order race, now measured.

Entry 33 said container-internal observability was "UNVERIFIED, not established" — true when
written, but ADR-0249/0250/0251 measured it. The entry now records the mechanism: a container
runtime that starts before the probe never enters the tracker, so nothing it spawns is
tracked. Starting the probe 4 seconds early yields 6-7 `credfix` and 58 `cat` events; starting
them together yields zero. `crun` shows 14 EXEC events in the collector capture against 810
with an early probe.

It also records both rejected fixes — widening `-c` makes `conmon` tracked but leaves `cat`
invisible at +39% event volume, and `process_snapshot_is_root` seeds only `target_pid` or a
`comm` matching `-c`.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs" / "capabilities.json"
ADR = ROOT / "docs" / "adr" / "0252-the-container-limitation-is-a-start-order-race.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_entry_no_longer_says_unmeasured() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][33]
    assert "UNVERIFIED, not established" not in entry
    assert "depends on probe start order" in entry


def test_the_entry_records_the_measured_contrast() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][33]
    assert "14" in entry and "810" in entry
    assert "6-7" in entry


def test_the_entry_records_the_rejected_fix_cost() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][33]
    assert "+39%" in entry
    assert "reverted" in entry


def test_the_entry_names_the_remaining_option() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][33]
    assert "cgroup-based tracking" in entry


def test_adr_records_the_35_adr_arc() -> None:
    text = _text(ADR)
    assert "0218" in text and "0252" in text
    assert "是错的" in text
