# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0060: the LLM must leave the hot path.

Measured 2026-11-23 on a live capture: `route_event` p50 6 µs, `graph_update` p50
2 µs, but `trigger` p95 **14.58 s** — the Observer call (12.8–15.9 s, and
successful, so a circuit breaker cannot help) ran inline. With the Observer off,
`trigger` p95 was **2.6 ms**. A 5,530× gap is a layering error, not tuning.

After the change: `trigger` p95 3.2 ms with `enrichment completed=3/3`.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0060-llm-must-leave-the-hot-path.md"
ENRICH = ROOT / "collector/src/responsibility/observer/enrichment.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_layering_error() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "14,581,225" in text or "14.58" in text
    # The comparison that proves it is a layering error.
    assert "5,530" in text
    assert "2,637" in text or "2.6" in text


def test_submit_never_blocks_the_analysis_path() -> None:
    source = _text(ENRICH)
    start = source.index("pub fn submit")
    body = source[start : start + 1200]
    assert ".await" not in body, "submit must not await"
    assert "dropped_full" in body, "a full queue must be counted, not back-pressured"


def test_a_dropped_request_is_never_a_verdict() -> None:
    source = _text(ENRICH)
    assert "abandoned" in source
    text = _text(ADR)
    assert "从未评审" in text and "评审后安全" in text


def test_trigger_does_not_call_the_llm_inline_by_default() -> None:
    runtime = _text(RUNTIME)
    assert "sync_observer_enabled" in runtime
    start = runtime.index("let inline_observer = sync_observer_enabled();")
    block = runtime[start : start + 900]
    assert "None" in block, (
        "the default path must pass no provider to the classifier"
    )


def test_the_ablation_switch_is_preserved_and_explained() -> None:
    runtime = _text(RUNTIME)
    assert "MTAGENTLENS_SYNC_OBSERVER" in runtime
    text = _text(ADR)
    assert "消融" in text, (
        "the sync switch exists because the published ablation used it"
    )


def test_enrichment_is_consumed_at_close() -> None:
    runtime = _text(RUNTIME)
    assert "drain_observer_enrichment" in runtime
    assert "record_abandoned" in runtime


def test_adr_records_that_capability_was_not_lost() -> None:
    """The first draft claimed a capability regression; measurement refuted it.

    Phase-2 already reviews the candidates phase-1 never presented (ADR-0049) and
    really calls the model, so deferring the trigger-path call did not remove the
    review. Both scenarios carried `all_candidate_versions_reviewed`.
    """
    text = _text(ADR)
    assert "能力并未回退" in text
    assert "all_candidate_versions_reviewed" in text
    assert "svf-002" in text and "svf-003" in text


def test_deferred_reviews_reach_the_verdict() -> None:
    """Folding them into the checkpoint is what makes the architecture whole."""
    text = _text(ADR)
    assert "已闭合" in text
    assert "folded" in text
    runtime = _text(RUNTIME)
    assert "drain_observer_enrichment_into" in runtime
    # It must run before the checkpoint is frozen, not after.
    fold = runtime.index("drain_observer_enrichment_into(")
    written = runtime.index('__mem!("checkpoint_written")')
    assert fold < written, (
        "deferred reviews must land before the checkpoint is frozen, or they are "
        "performed and then discarded"
    )


def test_abandoned_deferred_reviews_are_fail_closed() -> None:
    text = _text(ADR)
    assert "observer_failed" in text
    assert "Uncertain" in text
