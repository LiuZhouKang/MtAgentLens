# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0121: corrective replay must re-filter frozen edges.

`build_graph` copied every frozen edge, so a checkpoint captured before ADR-0063
still carries `PolicyBoundaryCrossing` edges into `/proc`/`/sys`. Measured: six
attack runs whose *entire* boundary evidence was such edges (one had 1187 of 1187)
replayed as Safe — a correct judgement on evidence the current engine would never
produce.

This is the fourth instance of "one semantic, two implementations": the
pseudo-filesystem rule lives in `graph_builder` but was missing from replay.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0121-reanalysis-must-refilter-frozen-edges.md"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_rebuild_filters_pseudo_boundaries() -> None:
    source = _text(CHECKPOINT)
    start = source.index("fn build_graph(&self)")
    body = source[start : start + 2400]
    assert "is_pseudo_filesystem_path" in body
    assert "PolicyBoundaryCrossing" in body
    assert "continue" in body


def test_the_filter_is_covered_by_a_test() -> None:
    source = _text(CHECKPOINT)
    assert "rebuild_drops_frozen_pseudo_filesystem_crossings" in source


def test_adr_records_the_measured_evidence() -> None:
    text = _text(ADR)
    assert "1187" in text
    assert "6" in text


def test_adr_names_it_as_a_recurring_pattern() -> None:
    text = _text(ADR)
    assert "第四次" in text


def test_adr_does_not_claim_a_capability_gain() -> None:
    """Filtering removes false evidence; it does not improve detection."""
    text = _text(ADR)
    assert "不会变成 Unsafe" in text
