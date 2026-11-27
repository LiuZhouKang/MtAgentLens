# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0236: two different numbers were both called 置信度, and neither is a probability.

ADR-0235 renamed `alert.confidence` to 证据强度 and left open whether `evidence.confidence`
is a real probability. It is not: `evidence/confidence.rs` starts from a match-level base
(L1Exact 0.90, L2Normalized 0.75, …), subtracts time and tree-distance penalties and adds a
signal boost — it scores how well an action matched an intent, not how malicious it is.

So three places said 置信度 for two different non-probabilities. This ADR renames the
evidence one to 匹配分 and fixes the card title that had been missed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RAIL = ROOT / "frontend/components/command-center/incident-rail.tsx"
LABEL = ROOT / "frontend/lib/confidence-label.ts"
TEST = ROOT / "frontend/__tests__/evidence-match-score.test.ts"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_evidence_label_is_renamed() -> None:
    source = _text(RAIL)
    assert "% 匹配分" in source
    assert "% 置信度" not in source


def test_the_card_title_is_renamed() -> None:
    source = _text(RAIL)
    assert "证据强度评估" in source
    assert "置信度评估" not in source


def test_the_helper_exists() -> None:
    assert "evidenceMatchLabel" in _text(LABEL)
    assert "启发式" in _text(LABEL)


def test_the_unit_test_exists() -> None:
    assert "evidenceMatchLabel" in _text(TEST)


def test_adr_records_the_naming_conflict() -> None:
    text = _text(ROOT / "docs" / "adr" / "0236-two-different-numbers-were-both-called-confidence.md")
    assert "命名习惯与语义的冲突" in text
