# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0214: an Unsafe alert claimed the graph was safe.

On the synthetic credential scenario the single alert carried `decision: Unsafe`,
`severity: Critical`, `confidence: 0.9997` — and yet its title read "no policy violations
detected" and its summary "graph appears safe".

The text layer branched on the display profile but never on the decision, so
`SafeBaseline` and `UnsafeByEngine` shared one sentence despite meaning opposite things,
and `generate_summary` returned the safe wording whenever claims were empty.

`generate_title` now separates the two profiles, and
`generate_summary_for_decision` picks wording by verdict: with no claims and an Unsafe or
Uncertain decision it says the absence of claims is missing evidence, not safety.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0214-an-unsafe-alert-claimed-the-graph-was-safe.md"
TEXT = ROOT / "collector/src/responsibility/claims/text.rs"
BUILDER = ROOT / "collector/src/responsibility/claims/alert_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_two_profiles_no_longer_share_a_sentence() -> None:
    source = _text(TEXT)
    assert (
        "DisplayProfile::SafeBaseline | DisplayProfile::UnsafeByEngine" not in source
    ), "the safe and engine-unsafe profiles must not share wording"


def test_the_decision_aware_summary_exists() -> None:
    assert "pub fn generate_summary_for_decision" in _text(TEXT)


def test_the_builder_passes_the_decision() -> None:
    source = _text(BUILDER)
    assert "generate_summary_for_decision(claims, graph, decision.clone())" in source


def test_adr_records_the_contradiction() -> None:
    text = _text(ADR)
    assert "0.9997" in text
    assert "判决说 Unsafe，文字说 Safe" in text


def test_adr_keeps_the_confidence_question_open() -> None:
    text = _text(ADR)
    assert "高置信度从何而来" in text
