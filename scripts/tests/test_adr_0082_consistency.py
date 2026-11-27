# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0082: `confidence` is not a sort key, and both layers must agree.

Measured on 552 alerts: within a `(decision, severity)` group, `confidence`'s AUROC
against the run label is 0.31–0.60 — for `Uncertain`/`Warning` (n=91) it is
**0.3085**, i.e. higher confidence predicts *benign*. Sorting on it presents the
weakest rows first while looking principled.

ADR-0081 shipped the two implementations inconsistent (frontend omitted
`confidence`); that was found by reading both, not by a test. This ADR aligns them
and adds the test.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0082-confidence-is-not-a-sort-key.md"
READER = ROOT / "collector/src/responsibility/persistence/reader.rs"
SORT = ROOT / "frontend/lib/alert-sort.ts"
CONSISTENCY = ROOT / "scripts/tests/test_alert_sort_consistency.py"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_reversal() -> None:
    text = _text(ADR)
    assert "0.3085" in text
    assert "高置信度反而更可能" in text


def test_neither_layer_sorts_on_confidence() -> None:
    reader = _text(READER)
    start = reader.index("pub fn get_alerts_by_weight")
    ordering = reader[start:].split("ORDER BY", 1)[1].split("timestamp_ns DESC", 1)[0]
    assert "confidence DESC" not in ordering
    assert "confidence" not in _text(SORT)


def test_the_backend_ranks_are_explicit() -> None:
    """`ELSE 2` let an unknown decision silently inherit `Safe`'s priority."""
    reader = _text(READER)
    start = reader.index("pub fn get_alerts_by_weight")
    body = reader[start : start + 2000]
    assert "WHEN 'Safe' THEN 2 ELSE 9" in body
    assert "WHEN 'Info' THEN 2 ELSE 9" in body


def test_the_cross_layer_test_exists_and_covers_both_sides() -> None:
    source = _text(CONSISTENCY)
    assert "test_neither_side_sorts_on_confidence" in source
    assert "test_both_sides_use_decision_then_severity_then_time" in source
    assert "test_the_rank_tables_cover_the_same_values" in source


def test_adr_states_what_was_not_verified() -> None:
    text = _text(ADR)
    assert "未做真实浏览器验证" in text
    assert "文本级" in text
