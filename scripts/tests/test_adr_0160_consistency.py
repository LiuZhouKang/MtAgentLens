# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0160: the Observer prompt was 69% redundant — trimmed.

ADR-0159 showed timeouts track prompt size. Breaking the prompt down found two
sources: `CandidateFacts` serialised every candidate with every `evidence_ids` UUID,
and rendered paths were never truncated (a `.venv` path is ~114 chars, eight categories
x eight entries is ~7,300 chars).

After capping candidates to 16, evidence ids to 3 each, and each rendered item to 64
chars, `prompt_chars` fell from 17,269-27,962 to 4,827-8,693 (-69%) and the success rate
went from 1/3 to 2/3.

One timeout remains at 8,693 chars (~2.2K tokens), so the reasoning model is still near
the 20 s budget — which is what makes ADR-0157's model question relevant again, now
with data instead of assumption.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0160-the-observer-prompt-was-69-percent-redundant.md"
LLM = ROOT / "collector/src/responsibility/observer/llm.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_candidates_use_the_real_cohort_cap() -> None:
    """ADR-0161 restored the full cohort; capping at 16 traded coverage for latency."""
    source = _text(LLM)
    assert "MAX_RENDERED_CANDIDATES: usize = 16" not in source
    assert "candidates::MAX_REVIEW_CANDIDATES;" in source


def test_evidence_ids_are_no_longer_enumerated() -> None:
    """ADR-0163 removed the per-id list entirely; only the total is reported."""
    source = _text(LLM)
    assert "MAX_EVIDENCE_IDS_PER_CANDIDATE" not in source
    assert "candidate.evidence_ids.len()" in source


def test_rendered_items_are_clipped() -> None:
    source = _text(LLM)
    assert "MAX_RENDERED_ITEM_CHARS: usize = 64" in source


def test_adr_records_the_measured_reduction() -> None:
    text = _text(ADR)
    assert "27,962" in text
    assert "8,693" in text
    assert "69%" in text


def test_adr_records_the_open_inconsistency() -> None:
    """Candidate cap and id-list cap must agree; that is not fixed yet."""
    text = _text(ADR)
    assert "候选上限与 id 列表上限必须一致" in text
