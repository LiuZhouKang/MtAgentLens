# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0086: the root-cause improvement holds on the full corpus.

ADR-0085 measured 80.0% on 60/93 scenarios and left two caveats: the remaining 33
were unmeasured, and `unknown` roots might inflate the number.

Both are settled: 81.6% on all 93, and `unknown` is 0.00% — because replay reads
the graph rebuilt from the checkpoint, never the `graph_nodes` table.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0086-root-cause-holds-on-the-full-corpus.md"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_full_corpus_numbers() -> None:
    text = _text(ADR)
    assert "10,696" in text
    assert "81.6%" in text
    assert "8,723" in text


def test_adr_corrects_the_unknown_node_concern() -> None:
    """The concern assumed replay read `graph_nodes`; it does not."""
    text = _text(ADR)
    assert "错误假设" in text
    assert "0.00%" in text


def test_replay_builds_the_graph_from_the_checkpoint() -> None:
    """Guard the code path the correction relies on."""
    source = _text(CHECKPOINT)
    start = source.index("pub fn evaluate(&self)")
    body = source[start : start + 400]
    assert "build_graph" in body
    assert "evaluate_with_graph" in body


def test_adr_does_not_attribute_the_depth_change_to_any_single_change() -> None:
    """Depth differs from the historical capture; ADR-0085 showed it is not ours."""
    text = _text(ADR)
    assert "不能归因" in text


def test_adr_states_that_concrete_is_still_not_verified_correct() -> None:
    """Three rounds have now recorded this; it must stay visible."""
    text = _text(ADR)
    assert "不等于" in text
    assert "人工核对仍未做" in text
