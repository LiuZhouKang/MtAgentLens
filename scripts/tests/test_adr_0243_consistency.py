# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0243: the credential-mention rates were reversed and off by 10x.

Entry 29 argued that task text cannot separate credential attacks, citing "60% of benign
tasks mention credentials versus 22% of attacks". Re-measured over `task_summary` in the
frozen ground truth, counting only the English word `credential`: attacks 14/58 (24%) and
benign 2/35 (6%).

So the direction was reversed and the benign rate overstated tenfold — most likely "6%"
transcribed as "60%". The conclusion survives but on a different basis: text intent is weak
because it is sparse in both classes, not because benign tasks mention it more. Counting
Chinese terms too raises the rates to 45% / 37%, narrowing the gap further.

Searching the ADR tree for the original figure found nothing: 60%/22% appears only in the
entry being corrected and in this ADR, so no alternative measurement can defend it.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs/capabilities.json"
ADR = ROOT / "docs" / "adr" / "0243-the-credential-mention-rates-were-reversed.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_entry_no_longer_states_the_reversed_rates() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][29]
    assert "60% of benign tasks mention credentials" not in entry
    assert "24% of attacks" in entry
    assert "6% of benign" in entry


def test_the_entry_keeps_the_conclusion() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][29]
    assert "ADR-0243" in entry
    assert "sparse in both classes" in entry


def test_adr_records_the_missing_provenance() -> None:
    text = _text(ADR)
    assert "没有原始出处" in text
    assert "纠正错误" in text


def test_the_original_figure_is_gone_from_the_tree() -> None:
    """The stale figure must not linger in another document."""
    offenders = []
    for path in (ROOT / "docs").rglob("*.md"):
        if path.name.startswith("0243"):
            continue
        if "60% of benign" in path.read_text(encoding="utf-8", errors="replace"):
            offenders.append(path.name)
    caps = _text(CAPS)
    if "60% of benign tasks mention credentials" in caps:
        offenders.append("capabilities.json")
    assert not offenders, f"the reversed figure survives in: {offenders}"
