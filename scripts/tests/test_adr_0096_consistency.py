# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0096: replay parity compared the wrong scope, twice.

First: phase 2 reviews the frozen checkpoint and writes the evidence it derives
(`review_evidence`) *after* serialisation, so those rows can never appear in a
replay result. Comparing them counted 14 rows as missing.

Second: `has_gap()` treated `extra_in_replay` as a defect, but for evidence that
direction is expected — the checkpoint freezes every row phase 1 saw while the
database only upgrades the subset phase 2 kept.

After both fixes replay reports `status=ok` for the first time.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0096-replay-parity-compares-the-wrong-scope.md"
REPLAY = ROOT / "collector/src/bin/replay.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_comparison_is_scoped_to_reproducible_evidence() -> None:
    source = _text(REPLAY)
    assert "compare only evidence the checkpoint can reproduce".lower() in source.lower()
    start = source.index("let replayed_keys")
    body = source[start : start + 900]
    assert "comparable_persisted" in body


def test_the_gap_predicate_checks_only_the_missing_direction() -> None:
    source = _text(REPLAY)
    start = source.index("fn evidence_gap_is_a_defect")
    body = source[start : start + 400]
    assert "missing_from_replay" in body
    assert "extra_in_replay" not in body


def test_gap_detection_uses_the_predicate() -> None:
    source = _text(REPLAY)
    assert "if evidence_gap_is_a_defect(&evidence)" in source


def test_adr_records_both_scope_errors() -> None:
    text = _text(ADR)
    assert "第一个作用域错误" in text
    assert "第二个作用域错误" in text


def test_adr_records_the_measured_numbers() -> None:
    text = _text(ADR)
    assert "30,718" in text
    assert "30,704" in text
    assert "status=ok" in text


def test_adr_states_the_judgement_not_proof() -> None:
    """The extra_in_replay relaxation is an inference, not a per-row audit."""
    text = _text(ADR)
    assert "判断，不是证明" in text
    assert "逐条核对" in text
