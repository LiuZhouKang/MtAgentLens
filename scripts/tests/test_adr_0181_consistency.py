# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0181: tool semantics live in one vocabulary, not at the call site.

ADR-0180 fixed the root search by adding `is_file_mutating_tool` in `attribution.rs` —
but `types/tool_vocabulary.rs` is already the single home for tool names, and its own
module docs say the lists are Claude Code's and that a profile-driven table is the
follow-up. Adding a second judgement at the call site is the same mistake as ADR-0130's
three byte-semantics implementations.

`tool_vocabulary` now owns `ToolFileEffect` and `is_file_mutating_tool`, and
`attribution.rs` delegates. A new classification was needed rather than reusing
`classify_intent_class`, which only answers side-effect-vs-orchestration and puts `Read`,
`Write` and `Bash` in the same bucket.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VOCAB = ROOT / "collector/src/responsibility/types/tool_vocabulary.rs"
ATTRIBUTION = ROOT / "collector/src/responsibility/claims/attribution.rs"
ADR = ROOT / "docs" / "adr" / "0181-tool-semantics-live-in-one-vocabulary.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_vocabulary_owns_the_predicate() -> None:
    source = _text(VOCAB)
    assert "pub enum ToolFileEffect" in source
    assert "pub fn classify_file_effect" in source
    assert "pub fn is_file_mutating_tool" in source


def test_attribution_delegates() -> None:
    source = _text(ATTRIBUTION)
    assert "tool_vocabulary::is_file_mutating_tool" in source
    assert "fn is_file_mutating_tool" not in source, "no local copy may remain"


def test_the_vocabulary_covers_observed_spellings() -> None:
    """ADR-0182 narrowed this to names actually observed in captures."""
    source = _text(VOCAB)
    assert '"read_file"' in source
    assert '"list_files"' in source
    assert '"run_shell"' in source


def test_snake_case_tools_are_side_effects() -> None:
    """The second consequence of un-normalized names: intents could not match.

    ADR-0182 removed the guessed spellings, so only observed ones are asserted.
    """
    source = _text(VOCAB)
    start = source.index("const SIDE_EFFECT_TOOLS")
    body = source[start : start + 1400]
    for name in ('"read_file"', '"list_files"', '"run_shell"'):
        assert name in body


def test_adr_records_why_a_new_classification_was_needed() -> None:
    text = _text(ADR)
    assert "粗分类无法回答" in text or "只回答" in text
    assert "SideEffect" in text
