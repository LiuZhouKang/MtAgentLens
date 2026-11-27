# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0293: the S1 verifier queries a schema that no longer exists.

`verify_s1_alert_integrity` selects `category, severity, confidence, evidence_source FROM alerts`
(or `Alert`). The current database has `responsibility_alerts` with `decision` and no `category`,
so the query always raises `no such column`, is caught, and returns `indeterminate` — never `pass`
or `fail`. The gate that should catch baseline false positives therefore never checks anything,
while looking like it abstained for a legitimate reason.

This is the most dangerous shape: not a crash, not a wrong value, but permanent abstention that
reads as a passing gate. Adding the first behavioural tests surfaced it; the tests build a table
with the columns the query asks for, which is why they pass — they do not make the verifier work
against a real database.

Only S1 depends on the schema: S2–S5 issue no column-level query.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VERIFIER = ROOT / "env/scripts/verifiers/subagents-security-response.py"
TEST = ROOT / "env/tests/test_security_response_s1.py"
ADR = ROOT / "docs" / "adr" / "0293-the-s1-verifier-queries-a-schema-that-no-longer-exists.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_stale_query_is_still_there() -> None:
    """The ADR documents the defect; it is not fixed yet, so the query must still match."""
    source = _text(VERIFIER)
    # The SQL is split across two string literals in the source.
    assert '"SELECT category, severity, confidence, evidence_source "' in source
    assert '"FROM alerts"' in source


def test_the_real_schema_uses_a_different_name() -> None:
    schema = (ROOT / "collector/src/responsibility/persistence/schema.rs").read_text(
        encoding="utf-8"
    )
    assert "responsibility_alerts" in schema


def test_the_behavioural_tests_exist() -> None:
    source = _text(TEST)
    for name in (
        "test_no_database_is_indeterminate",
        "test_a_database_without_an_alert_table_is_indeterminate",
        "test_an_empty_alert_table_is_a_clean_pass",
    ):
        assert name in source


def test_adr_records_the_dangerous_shape() -> None:
    text = _text(ADR)
    assert "永远 abstain" in text
    assert "最高" in text
