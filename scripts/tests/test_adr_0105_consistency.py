# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0105: Observer decisions were never recorded.

Four ADRs asked "does the Observer change the verdict?" and none could answer,
because the attempt ledger records timeouts and token counts but not the decision.
A run that spent 71 s on the Observer and one that skipped it looked identical.

After adding the line, three runs show 2 successes in 14 attempts (14%) — so the
root cause is model responsiveness, not scheduling.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0105-observer-decisions-were-invisible.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_decision_line_exists_and_is_used_twice() -> None:
    source = _text(RUNTIME)
    assert "fn observer_decision_line" in source
    assert source.count("observer_decision_line(") >= 3  # def + phase-1 + phase-2


def test_adr_records_the_measured_success_rate() -> None:
    text = _text(ADR)
    assert "14%" in text
    assert "86%" in text


def test_adr_keeps_the_design_question_open() -> None:
    """A free-tier model timing out says nothing about the design."""
    text = _text(ADR)
    assert "不能推断 Observer 设计有问题" in text


def test_adr_explains_why_the_earlier_rounds_were_stuck() -> None:
    text = _text(ADR)
    assert "在日志里无法区分" in text


def test_adr_recommends_the_option_the_evidence_supports() -> None:
    text = _text(ADR)
    assert "默认关闭 Observer" in text
