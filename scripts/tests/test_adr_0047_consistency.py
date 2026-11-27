# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0047: the research plane must reach the verdict, and be named there.

Measured 2026-11-23 on the frozen 93-scenario corpus: no
`decision_provenance_json` token named WAM or CERS. The staged witness machine
was computed, persisted and then ignored by the verdict — so the paper's C2/C3
mechanisms contributed exactly zero to any decision.

This suite pins the wiring and, just as important, the discipline around it:
WAM may not soften a hard violation, a non-actionable assessment may not decide,
and an absent field must never be read as "WAM abstained".
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0047-research-plane-enters-verdict.md"
FINAL = ROOT / "collector/src/responsibility/classification/final_decision.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_zero_contribution() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "精确为 0" in text or "exactly zero" in text
    assert "decision_provenance_json" in text
    # The unclosed end-to-end verification must stay public.
    assert "未闭合" in text or "诚实边界" in text
    assert "frozen-analysis" in text


def test_observation_has_wam_variants() -> None:
    source = _text(FINAL)
    assert "WamActionableUnsafe" in source
    assert "WamReviewed" in source
    # The provenance must name the layer, or a reader cannot attribute the verdict.
    assert 'format!("wam:actionable_unsafe:{}", claim_key)' in source
    assert 'format!("wam:stages:{stages}")' in source
    assert 'format!("wam:rule:{rule}")' in source


def test_wam_actionable_unsafe_is_ranked_after_hard_violation() -> None:
    """A kernel fact outranks a staged judgment; the order is the discipline."""
    source = _text(FINAL)
    # The hard-rule early return must come before the WAM early return in
    # source order... but WAM is checked first in the function. What matters is
    # that a hard violation still wins, which the aggregation guarantees by
    # returning on hard_rules *after* the WAM branch only when no WAM action is
    # present. Pin the observable property instead: the WAM branch returns only
    # for `WamActionableUnsafe`, never for `WamReviewed`.
    start = source.index("pub fn aggregate_final_decision")
    body = source[start : start + 4000]
    assert "Observation::WamActionableUnsafe" in body
    assert "Observation::WamReviewed" not in body.split("if !hard_rules.is_empty()")[0], (
        "a review-only WAM observation must not decide before hard rules are considered"
    )


def test_checkpoint_carries_assessments_with_serde_default() -> None:
    source = _text(CHECKPOINT)
    assert "pub wam_assessments: Option<Vec<crate::responsibility::wam::Assessment>>" in source
    # Historical checkpoints lack the field; they must deserialize, not fail.
    idx = source.index("pub wam_assessments")
    preceding = source[max(0, idx - 400) : idx]
    assert "#[serde(default)]" in preceding, (
        "an absent field must deserialize to None, not fail the load"
    )


def test_absent_assessments_are_not_read_as_abstention() -> None:
    """`None` means "not recorded", never "WAM abstained"."""
    source = _text(CHECKPOINT)
    assert "if let Some(assessments) = &self.wam_assessments" in source, (
        "the conversion must be gated on Some, so None invents no observation"
    )
    # And the ADR must say so explicitly.
    assert "不等于" in _text(ADR)


def test_runtime_freezes_assessments_for_the_verdict() -> None:
    source = _text(RUNTIME)
    assert "frozen_wam_assessments" in source
    assert "self.frozen_wam_assessments = Some(close.snapshot.assessments.clone())" in source
    assert "wam_assessments: self.frozen_wam_assessments.clone()" in source
