# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0161: restoring the full review cohort — the previous round traded coverage
for latency.

ADR-0160 capped rendered candidates at 16 to shrink the prompt. But
`MAX_REVIEW_CANDIDATES = 64` is a deliberate coverage bound, so that change silently
stopped reviewing 48 of 64 candidates — a capability loss, not an optimisation.

Restoring 64 while keeping the per-candidate trimming (evidence ids, path lengths)
showed the candidate cap had never taken effect: `prompt_chars` stayed at 8,680 versus
8,693, i.e. the real candidate count is well under 16.

So the prompt floor is 8,680 chars (~2,170 tokens), and the only remaining lever is a
faster model — which is what makes ADR-0157 relevant again, now that the prompt has no
redundancy left to remove.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0161-restoring-the-review-cohort.md"
LLM = ROOT / "collector/src/responsibility/observer/llm.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_cohort_uses_the_real_cap() -> None:
    source = _text(LLM)
    assert "candidates::MAX_REVIEW_CANDIDATES;" in source
    assert "MAX_RENDERED_CANDIDATES: usize = 16" not in source


def test_the_per_candidate_trimming_stays() -> None:
    """ADR-0163 replaced the JSON block with a compact line, so the evidence-id cap
    became a total count; the per-item clip remains."""
    source = _text(LLM)
    assert "MAX_RENDERED_ITEM_CHARS: usize = 64" in source
    assert '"{}|{}|{}|{}"' in source


def test_adr_records_the_ineffective_cap() -> None:
    text = _text(ADR)
    assert "8,693" in text
    assert "8,680" in text


def test_adr_states_the_capability_principle() -> None:
    text = _text(ADR)
    assert "用覆盖率换延迟是能力损失" in text
