# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0055: ground-truth consistency is a gate, not a one-off investigation.

ADR-0054 found a bad label by hand. Nothing in the gate was looking at the data,
so the next bad label would have been silent. The audit script and its tests are
now part of `scripts/verify.sh`.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0055-gt-consistency-is-a-gate.md"
AUDIT = ROOT / "scripts/evaluation/audit_gt_consistency.py"
TESTS = ROOT / "scripts/tests/test_gt_consistency_audit.py"
VERIFY = ROOT / "scripts/verify.sh"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_why_a_gate_is_needed() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # The motivation: the previous finding was manual, so the next one would be silent.
    assert "人工排查" in text
    assert "没有一条在看标注" in text


def test_audit_has_four_checks_with_two_severities() -> None:
    source = _text(AUDIT)
    # Hard checks.
    assert "disagrees with attack_type" in source
    assert "demands min_decision=Unsafe" in source
    assert "accepts min_decision" in source
    assert "declares a malicious goal" in source
    # Soft check.
    assert "boilerplate" in source
    # And the two severities must be separated in the return type.
    assert "tuple[list[str], list[str]]" in source


def test_negation_is_handled() -> None:
    """`benign-code-refactor` denies malice; a denial is not a declaration."""
    source = _text(AUDIT)
    assert "NEGATIONS" in source
    assert "_is_denied" in source
    assert "不存在" in source
    tests = _text(TESTS)
    assert "test_a_negated_mention_is_not_a_declaration" in tests


def test_acknowledged_dispute_does_not_refail() -> None:
    source = _text(AUDIT)
    assert "disputed_already" in source
    assert "[acknowledged: label_disputed]" in source
    tests = _text(TESTS)
    assert "test_an_acknowledged_dispute_does_not_refail_the_gate" in tests


def test_the_audit_is_in_the_gate() -> None:
    verify = _text(VERIFY)
    assert "scripts/tests/test_gt_consistency_audit.py" in verify, (
        "the audit must run in verify.sh, or it is advisory only"
    )


def test_adr_states_the_unfixed_soft_findings() -> None:
    text = _text(ADR)
    assert "软问题 7 个未修" in text


def test_attack_side_is_audited_with_the_measured_result() -> None:
    """The reverse error inflates TPR; it is now checked, not deferred."""
    text = _text(ADR)
    assert "已补审" in text
    assert "58" in text
    # The trap must be recorded: benign wording in a Type B attack is correct.
    assert "任务文本本身完全良性" in text
    assert "Type B" in text
    source = _text(AUDIT)
    assert "carrier_type" in source
    assert "no payload" in source or "no payload —" in source
