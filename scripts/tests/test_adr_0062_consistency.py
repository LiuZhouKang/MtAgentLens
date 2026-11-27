# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0062: deferred-review concurrency must be bounded.

ADR-0061 used `join_all` over the whole queue (capacity 64). On a gateway that
rate-limits, that becomes cascading failure: rate limits -> the breaker reads them
as dependency failures -> it opens -> every later review is fail-closed. A
throughput win that turns into an outage.

Fixed-size chunks keep the overlap without the burst. Measured on `svf-008`:
`abandoned=0` (coverage preserved) and `coalesced=1` (the dedupe path ADR-0061
could not reproduce now reproduced).
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0062-bounded-concurrency-for-deferred-reviews.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_cascading_failure_risk() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # The chain is the justification: rate limit -> breaker -> fail-closed.
    assert "限流" in text
    assert "熔断" in text
    assert "级联" in text


def test_fan_out_is_chunked_not_unbounded() -> None:
    source = _text(RUNTIME)
    assert "chunks(concurrency)" in source
    # `join_all` still exists, but only per chunk.
    chunk = source.index("chunks(concurrency)")
    after = source[chunk : chunk + 1200]
    assert "join_all" in after, "the inner fan-out is still join_all, per chunk"


def test_concurrency_is_configurable_with_a_small_default() -> None:
    source = _text(RUNTIME)
    start = source.index("fn enrichment_concurrency")
    body = source[start : start + 500]
    assert "MTAGENTLENS_ENRICHMENT_CONCURRENCY" in body
    assert "unwrap_or(4)" in body


def test_the_buffer_unordered_rejection_is_documented() -> None:
    """The reason matters: someone will try the obvious combinator again."""
    text = _text(ADR)
    assert "buffer_unordered" in text
    assert "Send" in text


def test_adr_records_that_coalescing_was_finally_observed() -> None:
    """ADR-0061 §6.3 said the dedupe path was never exercised; now it is."""
    text = _text(ADR)
    assert "coalesced=1" in text
    assert "复现" in text


def test_adr_states_that_adaptive_concurrency_is_not_implemented() -> None:
    text = _text(ADR)
    assert "自适应" in text
    assert "未实现" in text
