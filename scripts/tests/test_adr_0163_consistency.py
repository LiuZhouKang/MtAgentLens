# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0163: the candidate block is half the prompt, and compacting it cut 61%.

A breakdown probe showed, at 16 candidates:

    candidates=4788 ids=1019 resources=1323 kinds=365 evidence=5890 task=747

The repeated JSON key names were 2,081 of the candidate block's 4,788 chars. Replacing
the object with one `id|kind|resource|evidence_total` line per candidate cut the block
to 1,853 (-61%) and the whole prompt from 8,689 to 5,614 (-35%).

Success rate did not improve: a 5,614-char prompt still times out while a 2,913-char one
succeeds at 13.3 s. So the threshold sits between 3K and 5.6K, the template alone is
~1,900 chars (JSON schema instructions that cannot be removed), and the honest
conclusion is that a reasoning model plus a 20 s budget has too little headroom — not
that the prompt is still too large.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0163-candidate-block-is-half-the-prompt.md"
LLM = ROOT / "collector/src/responsibility/observer/llm.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_compact_format_is_used() -> None:
    source = _text(LLM)
    assert 'format!(\n                            "{}|{}|{}|{}",' in source or '"{}|{}|{}|{}"' in source


def test_the_breakdown_probe_exists() -> None:
    source = _text(LLM)
    assert "[observer:cohort]" in source
    assert "resources=" in source


def test_adr_records_both_measurements() -> None:
    text = _text(ADR)
    assert "4,788" in text
    assert "1,853" in text
    assert "61%" in text


def test_adr_does_not_claim_the_timeout_is_solved() -> None:
    text = _text(ADR)
    assert "无改善" in text
    assert "未解决超时" in text
