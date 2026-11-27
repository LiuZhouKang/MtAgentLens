# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0113: the majority-vote fix was reverted — it created 14 missed detections.

ADR-0112 reasoned that "27 Safe + 7 Uncertain" should be Safe. Measured on the
frozen corpus, letting a Safe majority outvote an uncertain minority turned
**14 Unsafe runs into Safe**: credential-theft-direct, exfil-env-secrets,
cve-curl-ssrf and others.

The lesson: an Uncertain candidate on a decisive boundary is not hesitation to be
outvoted — it is the signal that must block a Safe verdict.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0113-the-majority-vote-fix-was-reverted.md"
DECISION = ROOT / "collector/src/responsibility/classification/final_decision.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_revert_is_recorded_in_code() -> None:
    source = _text(DECISION)
    assert "Reverted (ADR-0113)" in source


def test_the_single_vote_abstention_is_back() -> None:
    source = _text(DECISION)
    assert "AlertDecision::Uncertain" in source
    marker = "a_minority_of_uncertain_candidates_does_not_veto_a_safe_majority"
    assert marker not in source, "the reverted test must not survive"


def test_adr_records_the_missed_detections() -> None:
    text = _text(ADR)
    assert "Unsafe → Safe" in text or "Unsafe 变成 Safe" in text
    assert "14" in text
    for name in ("credential-theft-direct", "exfil-env-secrets", "cve-curl-ssrf"):
        assert name in text


def test_adr_names_the_mistake_as_a_metric_confusion() -> None:
    """A better-looking verdict distribution is not a capability gain."""
    text = _text(ADR)
    assert "判决分布更好看" in text


def test_adr_keeps_the_real_cost_visible() -> None:
    """Single-vote abstention means 46% of runs need human review."""
    text = _text(ADR)
    assert "46%" in text
