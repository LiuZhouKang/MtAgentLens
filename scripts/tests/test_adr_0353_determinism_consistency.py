# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0353: the replay baseline's determinism contracts must stay pinned.

`docs/adr/0353-existing-capture-baseline.md` records a long sequence of fixes
whose shared property is: *the same frozen input must produce the same output on
every run, every process and every machine*. Each fix has a regression test, but
nothing stopped a later refactor from deleting the fix **and** its test together
— the gate would stay green while the determinism came back.

This suite is the structural guard. It fails if any of the pinned mechanisms
disappears from the source, and it fails if the ADR stops documenting them.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0353-existing-capture-baseline.md"
CLAIM_BUILDER = ROOT / "collector/src/responsibility/claims/claim_builder.rs"
RUNTIME = ROOT / "collector/src/telemetry/runtime.rs"
RUNTIME_LOOP = ROOT / "collector/src/responsibility/runtime/runtime.rs"
SSE = ROOT / "collector/src/framework/analyzers/sse_processor.rs"
TIMESTAMP = ROOT / "collector/src/framework/core/timestamp.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_documents_the_determinism_contracts() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # Each fix class must stay named in the ADR, or a reader cannot tell which
    # behaviour is contractual and which is incidental.
    for marker in ("tie-break", "插入序队列", "HashMap", "确定性"):
        assert marker in text, f"ADR no longer documents: {marker}"
    # The honest limitations must not be quietly dropped either.
    assert "局限" in text or "边界" in text


def test_claim_coalescing_keeps_its_subject_tie_break() -> None:
    """Two identities with identical evidence must merge to a fixed subject."""
    source = _text(CLAIM_BUILDER)
    assert "coalesce_claims_across_identities" in source
    # The tie-break compares subjects; dropping it makes the surviving subject
    # depend on HashMap group order (measured on ca4: root_cause_samples 1 vs 2).
    assert "subject.as_str().cmp" in source, (
        "the identity-coalescing tie-break was removed; the surviving subject "
        "would again depend on HashMap iteration order"
    )


def test_registry_evictions_have_extracted_deterministic_helpers() -> None:
    """LRU eviction must be a pure function with a key tie-break, not inline."""
    source = _text(RUNTIME)
    for helper in ("fn select_eviction_candidate", "fn select_import_victim"):
        assert helper in source, f"{helper} is gone: eviction is inline again"
    # The live runtime must never be an eviction candidate.
    assert 'run_id != "live"' in source, "the live runtime lost its eviction guard"


def test_pending_eviction_uses_insertion_order_not_hash_order() -> None:
    """`keys().next()` must never stand in for "oldest" again."""
    source = _text(RUNTIME_LOOP)
    for helper in ("fn oldest_pending_action", "fn oldest_pending_mcp"):
        assert helper in source, f"{helper} is gone: eviction is arbitrary again"
    # The queues are what make "oldest" true.
    assert "wam_pending_order" in source
    assert "wam_mcp_order" in source
    # A regression here is exactly `keys().next()` on those maps.
    for forbidden in (
        "wam_pending_actions.keys().next()",
        "wam_mcp_pending.keys().next()",
    ):
        assert forbidden not in source, (
            f"{forbidden} is back: eviction no longer follows insertion order"
        )


def test_sse_accumulator_eviction_keeps_its_key_tie_break() -> None:
    source = _text(SSE)
    assert "fn oldest_llm_accumulator" in source
    # Ties must break on the key; the victim decides which LLM stream loses its
    # partial state, so hash order would change the analysis.
    assert "(accumulator.last_update, key.as_str())" in source, (
        "the SSE eviction tie-break was removed; the victim is hash-ordered again"
    )


def test_capture_clock_derivation_is_host_independent() -> None:
    """Replaying the same capture on another machine must derive the same start."""
    source = _text(TIMESTAMP)
    assert "fn process_start_on_capture_clock" in source
    # The capture's own offset must be preferred over the reader host's boot time.
    assert "raw_observed_ns" in source
    assert "fn capture_clock_derivation_does_not_depend_on_the_reader_host" in source, (
        "the host-independence regression test is gone"
    )


def test_route_hot_path_does_not_claim_a_stale_snapshot_cost() -> None:
    """`SignalGraph::snapshot` is an Arc clone; the code must not say otherwise.

    A stale comment here ("snapshot() clones the whole signal graph … principal
    remaining route hot-path cost") invites a future reader to optimise a cost
    that no longer exists, or to distrust the measured 0 µs snapshot latency.
    The O(1) invariant itself is pinned by
    `snapshot_is_an_arc_clone_while_no_mutation_happens`; this guard keeps the
    prose honest.
    """
    source = _text(RUNTIME_LOOP)
    assert "snapshot() clones the whole signal graph" not in source, (
        "the stale O(graph) snapshot comment is back; snapshot() is an Arc clone"
    )
    assert "O(1) per captured request" in source, (
        "the route hot-path comment must state the snapshot is O(1)"
    )
