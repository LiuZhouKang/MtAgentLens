# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0085: the root-cause change is measured, not assumed.

ADR-0083 changed root selection; ADR-0084 built the instrument; this ADR ran the
before/after. Same 60 scenarios, one variable:

| metric                | BEFORE    | AFTER      |
|-----------------------|-----------|------------|
| tracebacks            | 6,057     | 6,057      |
| root is not the agent | **0.0%**  | **80.0%**  |
| chain-depth histogram | identical | identical  |

The unchanged depth histogram is the check that the change did what it claimed:
selection, not chain construction.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0085-root-cause-before-after.md"
TRACEBACK = ROOT / "collector/src/responsibility/claims/traceback.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_both_measurements() -> None:
    text = _text(ADR)
    assert "6,057" in text
    assert "0.0%" in text and "80.0%" in text


def test_adr_explains_the_unchanged_depth_histogram() -> None:
    """Depth unchanged is the evidence the change stayed in scope."""
    text = _text(ADR)
    assert "链深未变是对的" in text
    assert "1,111" in text and "4,936" in text


def test_adr_explains_the_20_percent_remainder() -> None:
    text = _text(ADR)
    assert "1,209" in text
    assert "不是缺陷" in text


def test_the_baseline_measurement_was_removed_from_the_source() -> None:
    """A leftover `BASELINE MEASUREMENT` guard would silently disable the fix."""
    source = _text(TRACEBACK)
    assert "BASELINE MEASUREMENT" not in source
    assert "true || chain_edges" not in source


def test_adr_states_the_unknown_node_risk() -> None:
    """`unknown` roots are counted as non-agent, which would inflate the number."""
    text = _text(ADR)
    assert "unknown" in text
    assert "虚高" in text


def test_adr_states_that_concrete_is_not_the_same_as_correct() -> None:
    text = _text(ADR)
    assert "不等于" in text
    assert "人工" in text
