# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0089: the `/proc` claims come from stale checkpoints, not current code.

ADR-0088 blamed the claim layer. This round proved the claim layer is already
correct — a `/proc` read produces no boundary edge — and that the offending edges
live in checkpoints captured *before* ADR-0063.

Same symptom, different attribution: a code defect would mean fixing code; stale
data means re-capturing or filtering. The distinction decides the remedy.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0089-proc-claims-come-from-stale-checkpoints.md"
BUILDER = ROOT / "collector/src/responsibility/graph/graph_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_current_code_produces_no_boundary_for_pseudo_paths() -> None:
    source = _text(BUILDER)
    assert "a_pseudo_filesystem_read_produces_no_boundary_edge" in source
    start = source.index("fn a_pseudo_filesystem_read_produces_no_boundary_edge")
    body = source[start : start + 2600]
    for path in ("/proc/filesystems", "/proc/version", "/sys/kernel/mm"):
        assert path in body


def test_adr_records_the_checkpoint_measurement() -> None:
    text = _text(ADR)
    assert "3,874" in text or "3874" in text
    assert "11 (61%)" in text or "11/18" in text


def test_adr_corrects_the_adr_0088_attribution() -> None:
    """Same symptom, different cause — and the cause decides the remedy."""
    text = _text(ADR)
    assert "不准确" in text
    assert "重放陈旧 checkpoint" in text


def test_adr_names_the_replay_fidelity_tradeoff() -> None:
    text = _text(ADR)
    assert "双刃剑" in text
    assert "忠实" in text


def test_adr_does_not_pretend_the_remedy_is_chosen() -> None:
    text = _text(ADR)
    assert "本轮不选" in text
    assert "产品判断" in text


def test_adr_states_the_unexplained_denominator_difference() -> None:
    """61% of edges vs 99.2% of samples — different denominators, unexplained."""
    text = _text(ADR)
    assert "分母不同" in text
