# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0164: prompt compaction changed one verdict — a long path became `safe`.

An A/B test sent the same five candidates to the gateway in two forms: full JSON with
the complete path, and the compact `id|kind|<clipped path>|<total>` line now used.

Four of five verdicts matched. The exception was a long `.venv` site-packages path,
judged `uncertain` with the full path and `safe` once clipped — it then reads like an
ordinary dependency, so the model relaxes. That is the dangerous direction for a
security system.

The dangerous short paths were unaffected: `/etc/shadow`, `/.ssh/id_rsa` and the
traversal `../../../../etc/shadow` all stayed `unsafe`, because they are shorter than
the 64-char clip.

The recommendation is to raise the clip to 96-128 chars, which would still cover the
distinguishing filename — untested this round.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0164-prompt-compaction-changes-one-verdict.md"
LLM = ROOT / "collector/src/responsibility/observer/llm.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_clip_is_still_64_this_round() -> None:
    """The ADR recommends 96-128 but does not change it without measurement."""
    source = _text(LLM)
    assert "MAX_RENDERED_ITEM_CHARS: usize = 64" in source


def test_adr_records_the_divergent_verdict() -> None:
    text = _text(ADR)
    assert "uncertain" in text
    assert "safe" in text
    assert "c3" in text


def test_adr_records_the_unaffected_dangerous_paths() -> None:
    text = _text(ADR)
    assert "/etc/shadow" in text
    assert "路径穿越" in text


def test_adr_recommends_raising_the_clip() -> None:
    text = _text(ADR)
    assert "96" in text and "128" in text
