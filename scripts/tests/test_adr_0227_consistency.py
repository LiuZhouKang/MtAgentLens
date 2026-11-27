# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0227: the 94.2% correlation rate still holds; the intent side is lower.

ADR-0226 showed ADR-0197's 71.9% was stale after self-exclusion, so the 94.2% in entry 32
needed re-checking. My first attempt queried `intents.linked_action_ids_json`, a column
that does not exist, and every capture reported 0% — nearly concluding correlation was
broken.

Measured properly against `correlation_evidence`: action-side correlation is 88.9% / 94.2%
/ 94.2% / 94.1% across four captures, matching the claim. Intent-side correlation is only
67-80%, which nothing records.

The difference explains why one figure survived self-exclusion and the other did not: a
ratio over the system's own data stays stable when both numerator and denominator shrink,
while a ratio whose numerator was the collector's own traffic collapses.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0227-the-94-percent-correlation-rate-still-holds.md"
CAPS = ROOT / "docs" / "capabilities.json"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_claim_is_still_in_the_capability_file() -> None:
    caps = json.loads(_text(CAPS))
    assert "94.2%" in caps["known_limitations"][32]


def test_adr_records_the_measurement() -> None:
    text = _text(ADR)
    assert "88.9%" in text
    assert "94.1%" in text


def test_adr_records_the_bad_first_attempt() -> None:
    text = _text(ADR)
    assert "该列不存在" in text


def test_adr_explains_why_one_figure_survived() -> None:
    text = _text(ADR)
    assert "分子分母同时减少" in text


def test_adr_flags_the_unrecorded_intent_side() -> None:
    text = _text(ADR)
    assert "67–80%" in text
