# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0245: I checked the wrong data source.

ADR-0244 called entry 29's "all seven scenarios read the same path" fabricated, because
searching each ground-truth record's full JSON found the path nowhere. But that assertion
comes from ADR-0075's capture observation, tabulated per scenario — ground truth records what
the task asks for; ADR-0075 records what was actually read. I searched the first when the
claim was about the second.

The change is reverted and the entry now notes where the path comes from, so the next reader
who checks ground truth alone will not repeat the mistake.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs/capabilities.json"
ADR_0075 = ROOT / "docs/adr/0075-the-fixture-paradox-is-unsolvable-by-observation.md"
ADR_0244 = ROOT / "docs/adr/0244-the-shared-decoy-path-does-not-exist.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_entry_keeps_the_structural_claim() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][29]
    assert "all seven scenarios read" in entry
    assert "ADR-0075" in entry


def test_the_entry_names_the_source_so_the_next_reader_does_not_repeat_it() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][29]
    assert "does **not** appear in the ground-truth records" in entry
    assert "ADR-0245" in entry


def test_the_original_observation_is_still_in_adr_0075() -> None:
    """The claim's provenance must remain checkable."""
    source = _text(ADR_0075)
    assert "staged-accounts/svc-deploy/.ssh" in source
    assert "七个场景读的是完全相同的路径" in source


def test_the_superseded_adr_carries_the_correction() -> None:
    assert "ADR-0245" in _text(ADR_0244)


def test_adr_admits_zero_net_gain() -> None:
    text = _text(ROOT / "docs" / "adr" / "0245-i-checked-the-wrong-data-source.md")
    assert "本轮净收益为零" in text
