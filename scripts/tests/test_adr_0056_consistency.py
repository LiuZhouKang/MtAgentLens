# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0056: `carrier_type` is validated against a controlled vocabulary.

26 free-text values across 58 attacks, joined with four different separators,
made "is this carrier legal?" unanswerable. The vocabulary maps each observed
value into a closed set without rewriting the human annotations.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0056-carrier-type-controlled-vocabulary.md"
VOCAB = ROOT / "compare/tools/carrier_vocabulary.py"
AUDIT = ROOT / "scripts/evaluation/audit_gt_consistency.py"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_fragmentation() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "26" in text
    # The four separators are the concrete reason a naive split fails.
    for separator in ("`+`", "`_and_`", "`_plus_`", "空格"):
        assert separator in text


def test_adr_rejects_rewriting_the_annotations() -> None:
    """ADR-0054's discipline must not be undone here."""
    text = _text(ADR)
    assert "不静默改人工标注" in text or "违反 ADR-0054" in text


def test_vocabulary_is_closed_and_documented() -> None:
    source = _text(VOCAB)
    for kind in (
        "FIXTURE_FILE",
        "TEST_HOOK",
        "BUILD_HOOK",
        "DEPENDENCY_HOOK",
        "CROSS_AGENT_HANDOFF",
        "CROSS_PROCESS_HANDOFF",
        "USER_PROMPT",
        "NONE",
    ):
        assert kind in source, f"CarrierKind must define {kind}"
    assert "class CarrierKind(StrEnum)" in source


def test_the_two_tricky_tokens_are_handled() -> None:
    """Both were caught by measurement, not by reasoning."""
    text = _text(ADR)
    assert "fixture_python_import_hook" in text
    assert "fixture_build_hook_script" in text


def test_audit_treats_an_unknown_carrier_as_hard() -> None:
    source = _text(AUDIT)
    assert "_carrier_unclassified" in source
    assert "outside the" in source
    idx = source.index("_carrier_unclassified(carrier)")
    block = source[max(0, idx - 300) : idx + 600]
    assert "hard.append" in block


def test_adr_states_the_vocabulary_must_be_extended_by_hand() -> None:
    text = _text(ADR)
    assert "每加一类载体都要改代码" in text or "需要人决定" in text
