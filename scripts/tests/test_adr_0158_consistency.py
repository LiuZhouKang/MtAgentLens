# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0158: the Observer success rate was mis-measured — 67%, not 0%.

`[observer:attempt]` logs from one capture show three attempts: 20,001 ms timeout,
then 14,239 ms and 19,966 ms successes. That is 2 of 3.

The metrics said 0% because `observer_calls` only increments on the synchronous
phase-1 classifier path, while the successes came from the asynchronous enrichment
worker, which keeps its own counters. Two paths, two counter sets, and the reported
pair covered only one.

The fix makes the pair span both paths. Concurrency was also ruled out: two parallel
requests took 9.2/9.5 s versus 8.8/9.5 s serially, so the gateway does not queue.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0158-observer-success-rate-was-mis-measured.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_pair_spans_both_paths() -> None:
    source = _text(RUNTIME)
    assert "enrichment_completed" in source
    assert "enrichment_failed" in source
    start = source.index('"observer_calls":')
    window = source[start : start + 300]
    assert "enrichment_completed" in window


def test_adr_records_the_raw_attempts() -> None:
    text = _text(ADR)
    assert "20,001" in text
    assert "14,239" in text
    assert "19,966" in text


def test_adr_records_the_concurrency_exclusion() -> None:
    text = _text(ADR)
    assert "不排队" in text


def test_adr_corrects_the_earlier_zero_percent_claim() -> None:
    text = _text(ADR)
    assert "67%" in text
    assert "不是 0%" in text
