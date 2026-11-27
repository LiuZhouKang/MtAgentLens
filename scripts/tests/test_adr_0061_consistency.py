# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0061: deferred reviews must run concurrently.

Serial consumption with a fixed budget dropped a third of the reviews
(measured 2026-11-23: submitted=4, completed=2, abandoned=2). One review costs
~13 s, so a 30 s budget answered two. Three concurrent requests to the same
gateway completed in 4.0 s wall (serial ~9 s), so the endpoint pipelines well.

After the change: completed=3, abandoned=0.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0061-deferred-reviews-must-run-concurrently.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"
ENRICH = ROOT / "collector/src/responsibility/observer/enrichment.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_serial_loss() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "abandoned=2" in text or "completed=2" in text


def test_adr_records_the_refuted_hypothesis() -> None:
    """The dedupe hypothesis was wrong; saying so is part of the record."""
    text = _text(ADR)
    assert "证伪" in text
    assert "coalesced=0" in text


def test_reviews_are_fanned_out_with_a_per_future_deadline() -> None:
    source = _text(RUNTIME)
    assert "join_all" in source
    assert "timeout_at(deadline" in source, (
        "the deadline must bound each future so the phase stays bounded"
    )


def test_fail_closed_survives_concurrency() -> None:
    source = _text(RUNTIME)
    # ADR-0062 replaced `join_all` over everything with chunked fan-out; the
    # fail-closed handling sits after the chunk loop either way.
    start = source.index(
        "for ((request, candidates), outcome) in units.iter().zip(outcomes)"
    )
    body = source[start : start + 2600]
    assert "abandoned" in body
    assert "ObserverFailed" in body


def test_concurrency_is_bounded() -> None:
    """Unbounded fan-out can trip a rate-limiting gateway into breaker trips."""
    source = _text(RUNTIME)
    assert "enrichment_concurrency" in source
    assert "chunks(concurrency)" in source
    start = source.index("fn enrichment_concurrency")
    body = source[start : start + 500]
    assert "MTAGENTLENS_ENRICHMENT_CONCURRENCY" in body
    assert "unwrap_or(4)" in body


def test_coalescing_is_kept_even_though_it_was_not_the_cause() -> None:
    """Correct in general, even though it did not explain this measurement."""
    source = _text(ENRICH)
    assert "drain_coalesced" in source
    assert "coalesced" in source


def test_adr_states_the_unbounded_concurrency_gap() -> None:
    text = _text(ADR)
    assert "并发度无上限" in text
    assert "限流" in text
