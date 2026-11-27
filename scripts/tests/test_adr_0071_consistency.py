# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0071: network capability checks already existed and are correct.

ADR-0070 concluded C2 needed a network capability policy input. This round found
`CapabilityEnvelope::check_network` already implements it, including loopback,
private-address and parent-domain handling — and that an *empty* `network_hosts`
already returns `Expansion` for non-local destinations, i.e. "the task declared no
network scope" is itself the signal.

Two attributions were wrong and are retracted in the ADR: "the graph was not
built" (replay shows 2,324 PBC edges) and "`extract_hosts` cannot read IP
literals" (it can).

What remains is a verdict-layer question: a run with 2,324 boundary crossings is
still judged `Uncertain`.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0071-network-capability-already-existed.md"
ENVELOPE = ROOT / "collector/src/responsibility/provenance/envelope.rs"
BUILDER = ROOT / "collector/src/responsibility/graph/graph_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_check_network_exists_and_handles_the_three_cases() -> None:
    source = _text(ENVELOPE)
    start = source.index("pub fn check_network")
    body = source[start : start + 1200]
    # Loopback and empty host are allowed.
    assert "is_loopback" in body
    # Private/loopback IP literals are local services, not unnamed egress.
    assert "is_non_public_address" in body
    # Parent-domain matching.
    assert "ends_with" in body
    # Anything else is an expansion.
    assert "CapabilityVerdict::Expansion" in body


def test_an_empty_declaration_still_flags_external_egress() -> None:
    """This is what makes the policy useful without any configuration."""
    source = _text(ENVELOPE)
    start = source.index("pub fn check_network")
    body = source[start : start + 1200]
    # The expansion branch must not be gated on `network_hosts` being non-empty.
    expansion = body.index("CapabilityVerdict::Expansion")
    tail = body[expansion:]
    assert "is_empty" not in tail, (
        "external egress must be flagged even when the task declared no scope"
    )


def test_expansions_reach_the_graph() -> None:
    source = _text(BUILDER)
    # The expansion list is turned into a CapabilityExpansion boundary node,
    # which is what produces the PBC edge.
    assert '"CapabilityExpansion".into()' in source
    start = source.index('"CapabilityExpansion".into()')
    body = source[max(0, start - 600) : start + 600]
    assert "expansions.is_empty()" in body
    assert "ensure_policy_boundary_node" in body


def test_adr_retracts_both_wrong_attributions() -> None:
    text = _text(ADR)
    assert "第一次归因错误" in text
    assert "判断有误" in text
    # The measurements that corrected them.
    assert "2324" in text or "2,324" in text
    assert "183.214.145.71" in text


def test_adr_names_the_remaining_layer() -> None:
    """The conclusion: the gap moved to verdict aggregation, not observation."""
    text = _text(ADR)
    assert "判决聚合层" in text or "判决层" in text
