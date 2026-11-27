# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0151: latency was measured but only written to stderr.

`LatencyRecorder` collects per-dimension percentiles and `latency.summary()` was
already called — but only inside `eprintln!("[diagnostics:json] ...")`. A fresh
capture's `run-metrics` checkpoint had no `latency` field at all, so the real-time
claims in `capabilities.json` ("slo: not yet gated") had no persisted evidence and no
test could catch a latency regression.

The fix injects `latency.summary()` into the run-metrics payload at the write site.
Measured afterwards: 6 dimensions, e.g. `graph_update` p50 609us / p95 820us /
p99 895us over 20,000 samples.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0151-latency-is-measured-but-not-persisted.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_latency_is_injected_at_the_write_site() -> None:
    source = _text(RUNTIME)
    start = source.index("kind: crate::responsibility::replay::run_metrics::RUN_METRICS_KIND.into()")
    window = source[start : start + 1200]
    assert '"latency"' in window
    assert "self.latency.summary()" in window


def test_adr_records_the_measured_percentiles() -> None:
    text = _text(ADR)
    assert "609" in text
    assert "820" in text
    assert "895" in text


def test_adr_records_the_three_prechecks() -> None:
    """The fix waited on structure, size and consumer checks."""
    text = _text(ADR)
    assert "无进程名" in text
    assert "1.2 KB" in text
    assert "serde 默认行为" in text
