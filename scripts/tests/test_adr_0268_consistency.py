# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0268: the claim matrix did not state the coverage limit.

`docs/paper/claim-evidence-matrix.md` lists six retainable claims, each with the evidence and
the range of what the paper may say. None of them says the detection metrics hold only on
host-side behaviour — while `CURRENT-EVIDENCE.md` states exactly that ("systematic scope
limit, not sampling noise").

That matters because the matrix is the contract for what the paper may claim. A reader seeing
`ITT TPR 23/58` without the qualifier takes it as a whole-system rate, but `run_shell` — the one
MASleuth tool that can execute arbitrary behaviour — has roughly 11% coverage inside its
container.

The new section states that, and that "zero alerts" must never be read as "nothing happened".
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MATRIX = ROOT / "docs/paper/claim-evidence-matrix.md"
ADR = ROOT / "docs" / "adr" / "0268-the-claim-matrix-did-not-state-the-coverage-limit.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_limit_is_stated() -> None:
    text = _text(MATRIX)
    assert "检测数字的覆盖范围限定" in text
    assert "只在宿主侧行为上成立" in text


def test_the_rate_and_cause_are_named() -> None:
    text = _text(MATRIX)
    assert "11%" in text
    assert "ADR-0253" in text
    assert "run_shell" in text


def test_the_zero_alert_warning_is_present() -> None:
    text = _text(MATRIX)
    assert "不能" in text and "未发生" in text


def test_the_ring_buffer_condition_is_mentioned() -> None:
    assert "ringbuf" in _text(MATRIX)


def test_adr_names_the_inconsistency() -> None:
    text = _text(ADR)
    assert "两份文档不一致" in text
    assert "论文诚实性" in text
