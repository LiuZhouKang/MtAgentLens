# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0291: two more places read a missing table as clean.

Searching `except sqlite3.OperationalError` outside site-packages found four sites. Two are the
same defect as ADR-0290: `g4_certificate_audit._count` returned 0 for a missing table, and
`subagents-security-response` reported "no alerts produced" with `status: pass` and
`details: "No alerts table — clean baseline"`.

The second is the most dangerous of the family: a run whose phase 2 never persisted was judged a
clean baseline. Both now distinguish missing from empty — `None` for the count, `unproven` for
the status (a value the project already uses).
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
G4 = ROOT / "scripts/evaluation/g4_certificate_audit.py"
VERIFIER = ROOT / "env/scripts/verifiers/subagents-security-response.py"
ADR = ROOT / "docs" / "adr" / "0291-two-more-places-read-a-missing-table-as-clean.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_audit_count_distinguishes_missing() -> None:
    source = _text(G4)
    assert "def _count(conn: sqlite3.Connection, table: str, tables: set[str]) -> int | None:" in source
    assert "if table not in tables:" in source


def test_the_verifier_no_longer_passes_on_missing() -> None:
    """A missing alert table must not read as a clean baseline."""
    source = _text(VERIFIER)
    assert "No alerts table — clean baseline" not in source
    assert "analysis may not have persisted" in source


def test_the_status_matches_the_files_other_indeterminate_paths() -> None:
    """The aggregator only knows pass/fail/degraded/error; `indeterminate` is the local idiom."""
    source = _text(VERIFIER)
    assert source.count('"status": "indeterminate"') >= 3


def test_adr_records_the_four_sites() -> None:
    text = _text(ADR)
    assert "g4_certificate_audit" in text
    assert "subagents-security-response" in text
    assert "summarize_fpr" in text


def test_adr_names_the_worst_case() -> None:
    text = _text(ADR)
    assert "最危险" in text or "最严重" in text
