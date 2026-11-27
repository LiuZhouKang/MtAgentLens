# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0044's evidence-kind gate must stay implemented.

The ADR records that a UNIQUE certificate requires at least one *attested*
association witness, and that `attested` is a different dimension from
`witness_ok`. The dangerous regression is silent: someone could drop the
conjunct from the predicate (the existing tests would still pass, because the
attested gate only shows up in the singleton-candidate shape), or flip a
construction site to `attested: true` without a validated producer boundary.

This suite pins:
1. the ADR is accepted and names its regression tests;
2. `EvidenceNode` carries `attested`, defaulting to false;
3. the uniqueness predicate conjoins the attested witness;
4. production has no attestation channel yet — so UNIQUE must stay unreachable,
   which is what makes "zero false-unique" a design claim rather than a
   coverage side effect.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0044-unique-requires-attested-witness.md"
CERS = ROOT / "collector/src/responsibility/cers/mod.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_is_accepted_and_names_its_regression_tests() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "unique_without_any_attested_bridge_is_forbidden" in text
    assert (
        "unique_requires_singletons_benign_refuted_complete_coverage_and_attestation"
        in text
    )
    # The ADR must record that G4's UNIQUE certificates disappear — an ADR that
    # hides its own cost is not a decision record.
    assert "4 UNIQUE" in text or "全部消失" in text


def test_evidence_node_separates_attested_from_witness_ok() -> None:
    source = _text(CERS)
    struct_start = source.index("pub struct EvidenceNode")
    struct_end = source.index("impl Default for EvidenceNode")
    struct = source[struct_start:struct_end]
    assert "pub attested: bool" in struct, (
        "EvidenceNode must carry the attested dimension (ADR-0044)"
    )
    assert "pub witness_ok: bool" in struct, (
        "witness_ok must stay separate from attested"
    )
    # Default must be the conservative value: un-attested unless proven.
    default_start = source.index("impl Default for EvidenceNode")
    default_end = source.index("\n}", default_start)
    assert "attested: false" in source[default_start:default_end], (
        "attested must default to false — an observation is not an attestation"
    )


def test_uniqueness_predicate_conjoins_the_attested_witness() -> None:
    source = _text(CERS)
    # The predicate line is the single place uniqueness is granted.
    marker = "if all_singleton && benign_refuted && coverage.complete()"
    assert marker in source, "the uniqueness predicate moved; update this guard"
    line_end = source.index("\n", source.index(marker))
    predicate = source[source.index(marker) : line_end]
    assert "attested_witness" in predicate, (
        "the uniqueness predicate must require an attested witness (ADR-0044)"
    )
    # And the attested witness must be scoped to the certified slice.
    assert "attested && node.witness_ok" in source or "node.attested && node.witness_ok" in source


def test_production_has_no_attestation_channel_yet() -> None:
    """The ADR's honest state: no producer boundary sets `attested: true`.

    If this starts failing because an attestation channel was added, the ADR's
    §4 (how to legitimately restore UNIQUE) must be updated in the same change —
    that is the point of pinning the fact.
    """
    source = _text(CERS)
    assert "attested: true" not in source, (
        "no CERS construction site may hard-code attested: true; attestation must "
        "come from a validated producer boundary (ADR-0044 §4)"
    )
