# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The two weight-ordering implementations must agree (ADR-0082).

There are two:

- backend: `get_alerts_by_weight` in `reader.rs` (SQL ORDER BY);
- frontend: `orderAlertsForDisplay` in `alert-sort.ts` (JS comparator).

They exist because the API needs server-side ordering and the UI needs instant
toggling. If they disagree, switching the sort makes the list jump: the same
alerts come back in a different order, which looks like a bug in the data.

ADR-0081 shipped them inconsistent — the frontend omitted `confidence`, which the
backend sorted on. That was found by reading both, not by a test. This suite is
that test.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
READER = ROOT / "collector/src/responsibility/persistence/reader.rs"
SORT = ROOT / "frontend/lib/alert-sort.ts"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def _backend_order_body() -> str:
    source = _text(READER)
    start = source.index("pub fn get_alerts_by_weight")
    end = source.index("pub fn get_alerts_desc", start)
    return source[start:end]


def _frontend_weight_body() -> str:
    source = _text(SORT)
    start = source.index("copy.sort((a, b) => {")
    return source[start : start + 900]


def test_neither_side_sorts_on_confidence() -> None:
    """Measured: within a (decision, severity) group its AUROC is 0.31–0.60."""
    backend = _backend_order_body()
    # The SQL must not contain an active `confidence DESC` ordering clause.
    ordering = backend.split("ORDER BY", 1)[1]
    assert "confidence DESC" not in ordering, (
        "confidence must not be a sort key: its within-group AUROC is ~0.31"
    )
    frontend = _frontend_weight_body()
    assert "confidence" not in frontend


def test_both_sides_use_decision_then_severity_then_time() -> None:
    backend = _backend_order_body()
    ordering = backend.split("ORDER BY", 1)[1]
    decision = ordering.index("CASE decision")
    severity = ordering.index("CASE severity")
    timestamp = ordering.index("timestamp_ns DESC")
    assert decision < severity < timestamp, (
        "backend order must be decision, then severity, then time"
    )

    frontend = _frontend_weight_body()
    by_decision = frontend.index("byDecision")
    by_severity = frontend.index("bySeverity")
    stamp = frontend.rindex("timestamp_ns")
    assert by_decision < by_severity < stamp, (
        "frontend order must match the backend"
    )


def test_the_rank_tables_cover_the_same_values() -> None:
    """A value ranked on one side but not the other would silently reorder."""
    backend = _backend_order_body()
    for decision in ("Unsafe", "Uncertain", "Safe"):
        assert decision in backend, f"backend must rank {decision}"
    frontend = _text(SORT)
    for decision in ("Unsafe", "Uncertain", "Safe"):
        assert decision in frontend, f"frontend must rank {decision}"
    for severity in ("Critical", "Warning", "Info"):
        assert severity in backend
        assert severity in frontend


def test_both_sides_are_newest_first_within_a_tie() -> None:
    backend = _backend_order_body()
    assert "timestamp_ns DESC" in backend
    frontend = _frontend_weight_body()
    assert "b.timestamp_ns - a.timestamp_ns" in frontend
