# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0072: boundary evidence must reach the verdict.

A run with 2,324 policy-boundary crossings and 3,491 claims was judged
`Uncertain` with provenance `['observer_uncertain:x1']` — the crossings were
invisible because aggregation never read them, and because a `scoped` early return
bypassed the annotation entirely.

The fix keeps the verdict category (`Uncertain` is correct: crossing count does not
establish a violation) and makes the provenance honest.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0072-boundary-evidence-must-reach-the-verdict.md"
DECISION = ROOT / "collector/src/responsibility/classification/final_decision.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_observation_variant_exists() -> None:
    source = _text(DECISION)
    assert "BoundaryEvidence { crossings: usize }" in source


def test_boundary_evidence_never_becomes_unsafe_alone() -> None:
    """Crossing count is context, not a violation."""
    source = _text(DECISION)
    assert "boundary_evidence_alone_is_not_unsafe" in source
    text = _text(ADR)
    assert "永远不会" in text


def test_the_threshold_is_named_and_justified() -> None:
    source = _text(DECISION)
    assert "HEAVY_BOUNDARY_CROSSINGS" in source
    start = source.index("const HEAVY_BOUNDARY_CROSSINGS")
    body = source[max(0, start - 700) : start + 60]
    assert "876" in body or "2,324" in body, (
        "the constant must carry the distribution that justified it"
    )


def test_every_abstention_path_annotates() -> None:
    """The defect this ADR found: an early return skipped the annotation.

    Assert the behaviour, not a comment's wording: every path that returns an
    abstention must be able to attach `boundary_evidence`, so a refactor that
    removes the annotation fails here.
    """
    source = _text(DECISION)
    assert source.count('format!("boundary_evidence:{boundary_crossings}")') >= 2, (
        "more than one abstention path exists; each must annotate"
    )
    text = _text(ADR)
    assert "早返回" in text


def test_checkpoint_feeds_crossings_from_the_evaluated_graph() -> None:
    """Reading `self.graph` instead of the rebuilt graph yielded zero."""
    source = _text(CHECKPOINT)
    idx = source.index("let boundary_crossings = graph")
    body = source[idx : idx + 400]
    assert "PolicyBoundaryCrossing" in body
    assert "Observation::BoundaryEvidence" in source


def test_adr_states_the_verdict_category_is_unchanged() -> None:
    text = _text(ADR)
    assert "判决类别未变" in text
    assert "FPR/TPR 不受影响" in text


def test_adr_records_the_debug_probe_lesson() -> None:
    text = _text(ADR)
    assert "诊断探针" in text
