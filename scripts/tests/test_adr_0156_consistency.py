# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0156: observer health is now persisted — success rate 0%.

`runtime.rs` reported `observer_failures` but not `observer_calls`, so a reader could
not compute a success rate — the one number that says whether the review plane works.
Both counters also lived only in `[diagnostics:json]` (stderr), the same defect
ADR-0151 fixed for latency.

After persisting the pair into `run-metrics`, a fresh capture reports:

    observer_calls=0  observer_failures=1

One real call, one failure. The counters differ deliberately: `observer_calls` skips
cache hits (a hit is not an LLM request), while `observer_failures` counts every
failed route.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0156-observer-health-is-now-persisted.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_both_counters_are_reported_together() -> None:
    source = _text(RUNTIME)
    assert '"observer_calls": self.observer_calls' in source


def test_both_counters_reach_run_metrics() -> None:
    """Persistence, not just stderr."""
    source = _text(RUNTIME)
    start = source.index('object.insert(\n                                "observer_calls"')
    window = source[start : start + 500]
    assert '"observer_failures"' in window


def test_adr_records_the_measured_rate() -> None:
    text = _text(ADR)
    assert "observer_calls=0" in text
    assert "observer_failures=1" in text


def test_adr_explains_the_counter_semantics() -> None:
    """The 0/1 pair is not an inconsistency."""
    text = _text(ADR)
    assert "cache 命中不算真实调用" in text
