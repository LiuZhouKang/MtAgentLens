# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0045: identity and correlation must not depend on the transport.

The defect: on a plain-HTTP model gateway (the local magpie gateway on
`http://127.0.0.1:3425`) the identity layer produced no components at all, so the
graph was never built and the whole decision layer was unreachable — measured
60/60 benign captures with `decision_provenance_json = ["no_observations", ...]`.

Three root causes were fixed. This suite pins each of them, so a later change
cannot quietly reintroduce the TLS coupling:

A. the agent process boundary (`comm`/`exe`) seeds identity components;
B. `Authoritative` confidence follows the witness kind, not the presence of TLS;
C. `can_correlate` accepts two processes in one agent component regardless of
   the direction of the process tree between them.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0045-identity-transport-decoupling.md"
UNION_FIND = ROOT / "collector/src/responsibility/identity/union_find.rs"
SNAPSHOT = ROOT / "collector/src/responsibility/signals/signal_snapshot.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_is_accepted_and_records_the_measured_impact() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # The ADR must record the measured defect, not a hypothetical one.
    assert "0/60" in text, "the ADR must record that no identity was produced"
    assert "tls_sessions" in text
    # And the end-to-end verification numbers.
    assert "Authoritative" in text
    assert "correlation_evidence" in text
    for test_name in (
        "agent_process_without_tls_is_still_an_agent_component",
        "same_agent_component_correlates_regardless_of_tree_direction",
        "different_agent_components_never_correlate",
    ):
        assert test_name in text, f"the ADR must name {test_name}"


def test_process_boundary_seeds_identity_components() -> None:
    """Root cause A: the boundary must be a seed, or a non-TLS agent vanishes."""
    source = _text(UNION_FIND)
    # The seed block must consult the policy-based boundary check.
    seed_marker = "let mut seed_set: HashSet<ProcessId>"
    assert seed_marker in source
    seed_block_start = source.index(seed_marker)
    seed_block_end = source.index("Deterministic seed order", seed_block_start)
    seed_block = source[seed_block_start:seed_block_end]
    assert "is_agent_process_with_policy" in seed_block, (
        "the agent process boundary must seed identity components (ADR-0045 root cause A)"
    )


def test_confidence_follows_witness_kind_not_tls() -> None:
    """Root cause B: TLS must not be the only path to `Authoritative`."""
    source = _text(UNION_FIND)
    assert "boundary_attested" in source, (
        "confidence must consider boundary attestation (ADR-0045 root cause B)"
    )
    assert "delegation_attested" in source
    # The old shape — TLS as the sole condition — must be gone.
    assert "let confidence = if !tls_sessions.is_empty() {" not in source, (
        "confidence must not be decided by TLS presence alone"
    )


def test_can_correlate_is_component_first() -> None:
    """Root cause C: same-component processes correlate regardless of direction."""
    source = _text(SNAPSHOT)
    start = source.index("pub fn can_correlate")
    end = source.index("pub fn is_descendant_or_same", start)
    body = source[start:end]
    assert "process_to_agents" in body, (
        "can_correlate must consult the resolved agent components (ADR-0045 root cause C)"
    )
    # Component check must precede the tree walk: the tree walk is the
    # direction-dependent fallback, so reading it first would keep the defect.
    component_pos = body.index("process_to_agents")
    tree_pos = body.index("is_descendant_or_same")
    assert component_pos < tree_pos, (
        "the component check must run before the tree fallback"
    )


def test_component_map_is_published_into_the_snapshot() -> None:
    """The field must be filled at runtime, or it is dead weight."""
    source = _text(RUNTIME)
    assert "process_to_agents" in source, (
        "runtime must publish resolved identities into the snapshot (ADR-0045 §3.4)"
    )
    assert "Arc::make_mut" in source
