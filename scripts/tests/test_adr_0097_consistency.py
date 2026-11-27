# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0097: replay fidelity holds for what actually decides.

ADR-0096 made `status=ok` by excluding evidence the checkpoint cannot reproduce.
The open question was whether that exclusion could hide a real reproducibility
gap. Answer: no — the 14 extra rows are cited by zero claims, and all 16
claim-cited ids live inside the checkpoint.

The invariant is now checked on every replay instead of being assumed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0097-replay-fidelity-holds-for-what-decides.md"
REPLAY = ROOT / "collector/src/bin/replay.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_invariant_is_checked_on_every_replay() -> None:
    source = _text(REPLAY)
    assert "fn cited_evidence_outside_checkpoint" in source
    assert 'gap_sections.push("cited_evidence_outside_checkpoint"' in source


def test_adr_records_the_measured_citation_numbers() -> None:
    text = _text(ADR)
    assert "16" in text
    assert "0 条" in text


def test_adr_scopes_the_reproducibility_claim() -> None:
    """State exactly what is and is not reproducible."""
    text = _text(ADR)
    assert "设计边界" in text
    assert "未被引用的 evidence" in text


def test_adr_states_the_unresolved_origin_of_the_extra_rows() -> None:
    text = _text(ADR)
    assert "没有逐行追" in text
    assert "不是同一集合" in text


def test_adr_does_not_confuse_presence_with_support() -> None:
    text = _text(ADR)
    assert "不代表证据支持这个判决" in text
