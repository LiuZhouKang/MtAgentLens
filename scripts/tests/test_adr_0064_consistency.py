# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0064: an unclassifiable boundary crossing is an anomaly, not a violation.

`classify_claim_type` ended with `Default: generic policy violation`. So when the
graph said nothing about *which* policy applied, the system asserted that one was
broken. That is the same error ADR-0043/0044 forbid at the verdict layer, applied
one layer down.

`ResponsibilityAnomaly` already had downstream mappings (severity, traceback text,
alert text) and was never produced by anything — it was the type this branch was
always meant to emit.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0064-unclassified-crossing-is-an-anomaly.md"
BUILDER = ROOT / "collector/src/responsibility/claims/claim_builder.rs"
TYPES = ROOT / "collector/src/responsibility/types/alert_types.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_fallback_emits_an_anomaly() -> None:
    source = _text(BUILDER)
    start = source.index("fn classify_claim_type")
    body = source[start : start + 4000]
    # The last statement of the function is the fallback.
    assert "ResponsibilityClaimType::ResponsibilityAnomaly" in body
    # And the old comment must be gone.
    assert "Default: generic policy violation" not in body


def test_policy_violation_is_still_reachable_for_real_policies() -> None:
    """The change must not remove the type, only the fallback that misused it."""
    source = _text(BUILDER)
    start = source.index("fn classify_claim_type")
    body = source[start : start + 4000]
    assert "ResponsibilityClaimType::PolicyViolation" in body, (
        "a genuine policy match must still be able to produce PolicyViolation"
    )


def test_the_type_exists_and_is_documented() -> None:
    types = _text(TYPES)
    assert "ResponsibilityAnomaly" in types


def test_adr_records_that_the_type_was_never_produced() -> None:
    text = _text(ADR)
    assert "从未被产生" in text
    assert "四处下游" in text or "下游" in text


def test_adr_records_that_detection_was_not_weakened() -> None:
    """The measured PBC counts are the evidence for this claim."""
    text = _text(ADR)
    assert "18" in text
    assert "1169" in text
    assert "未削弱" in text


def test_three_tiers_are_documented_and_implemented() -> None:
    """Only changing the fallback made PolicyViolation unreachable; it needed tiers."""
    text = _text(ADR)
    assert "三层语义" in text
    assert "0.5" in text or "0.50" in text
    builder = _text(BUILDER)
    start = builder.index("fn classify_claim_type")
    body = builder[start : start + 4500]
    assert "!edge.evidence_refs.is_empty()" in body, (
        "the violation branch must be gated on evidence"
    )
    assert "boundary_crossing_tiers_stay_distinguishable" in builder


def test_adr_states_the_unmeasured_downstream_behaviour() -> None:
    text = _text(ADR)
    assert "未验证" in text or "未实测" in text
    assert "未测量" in text
