# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0294: the S1 verifier now reads the real schema, distinguishing Unsafe from Uncertain.

ADR-0293 found the verifier selected `category ... FROM alerts`, a shape the collector no longer
writes. This ADR adds a `responsibility_alerts` branch reading `decision`.

The first version treated every non-safe decision as a baseline false positive, which labelled a
real capture's single `Uncertain` (degraded capture) as "fail — baseline false positive". That is
wrong: `Uncertain` is an abstention, not a claim that benign work was bad.

Corrected semantics: Safe ⇒ pass, Uncertain ⇒ indeterminate, Unsafe ⇒ fail. Six behavioural tests
cover the paths, including all three real-schema cases.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VERIFIER = ROOT / "env/scripts/verifiers/subagents-security-response.py"
TEST = ROOT / "env/tests/test_security_response_s1.py"
ADR = ROOT / "docs" / "adr" / "0294-the-s1-verifier-now-reads-the-real-schema.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_it_reads_the_real_table() -> None:
    source = _text(VERIFIER)
    assert 'if "responsibility_alerts" in tables:' in source
    assert '"SELECT decision, severity FROM responsibility_alerts"' in source


def test_unsafe_fails_and_uncertain_abstains() -> None:
    source = _text(VERIFIER)
    start = source.index('if "responsibility_alerts" in tables:')
    body = source[start : start + 2600]
    assert 'str(row[0]) == "Unsafe"' in body
    assert '("Uncertain", "Warning")' in body


def test_six_behavioural_tests_exist() -> None:
    source = _text(TEST)
    assert source.count("def test_") >= 6
    assert "test_the_real_schema_with_an_uncertain_alert_is_indeterminate" in source


def test_adr_records_the_second_mistake() -> None:
    text = _text(ADR)
    assert "第一版修复又错了" in text
    assert "弃权" in text
