# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 attribution-capacity diagnostic.

The diagnostic answers "would re-capturing the same scenarios change the G4
result?" A ranking needs claims linked to evidence plus at least some confirmed
claims; a capture with an empty linking table and zero confirmed claims cannot
supply either.
"""
from __future__ import annotations

import json
import sqlite3
from pathlib import Path

from scripts.evaluation.g4_attribution_capacity import capacity_report


def _db(tmp_path: Path, claims: list[tuple[str, str]], evidence_rows: int = 0) -> Path:
    path = tmp_path / "capture.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE actions (action_id TEXT PRIMARY KEY);
        CREATE TABLE intents (intent_id TEXT PRIMARY KEY);
        CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY);
        CREATE TABLE responsibility_claims (
            claim_id TEXT PRIMARY KEY, claim_state TEXT, evidence_refs_json TEXT
        );
        CREATE TABLE responsibility_alerts (alert_id TEXT PRIMARY KEY);
        """
    )
    for index, (state, refs) in enumerate(claims):
        conn.execute(
            "INSERT INTO responsibility_claims VALUES (?, ?, ?)",
            (f"c-{index}", state, refs),
        )
    for index in range(evidence_rows):
        conn.execute("INSERT INTO correlation_evidence VALUES (?)", (f"e-{index}",))
    conn.commit()
    conn.close()
    return path


def test_empty_linking_table_means_no_rankable_evidence(tmp_path: Path) -> None:
    """The real capture has 1,852 claims, 0 evidence rows and 0 confirmed claims."""
    path = _db(
        tmp_path,
        [("Unproven", "[]")] * 3 + [("Ambiguous", '["e-1","e-2"]')],
        evidence_rows=0,
    )

    report = capacity_report(path)

    assert report["status"] == "COMPUTED"
    assert report["counts"]["responsibility_claims"] == 4
    assert report["counts"]["correlation_evidence"] == 0
    assert report["claims_without_evidence"] == 3
    assert report["claims_without_evidence_share"] == 0.75
    assert report["attribution_capacity_ok"] is False
    assert report["verdict"] == "current_collector_does_not_produce_rankable_evidence"


def test_evidence_plus_confirmed_claims_is_rankable(tmp_path: Path) -> None:
    """Both conditions are required: linked evidence *and* a confirmed claim.

    Evidence alone is not enough — a ranking that can only see ambiguous claims
    still has no root to rank.
    """
    path = _db(
        tmp_path,
        [("Confirmed", '["e-1"]'), ("Ambiguous", '["e-2"]')],
        evidence_rows=2,
    )

    report = capacity_report(path)
    assert report["confirmed_claims"] == 1
    assert report["attribution_capacity_ok"] is True
    assert report["verdict"] == "current_collector_produces_rankable_evidence"


def test_evidence_without_confirmed_claims_is_still_not_rankable(tmp_path: Path) -> None:
    """Guards the second half of the condition, which the real data also fails."""
    path = _db(tmp_path, [("Ambiguous", '["e-1"]')], evidence_rows=1)

    report = capacity_report(path)
    assert report["counts"]["correlation_evidence"] == 1
    assert report["confirmed_claims"] == 0
    assert report["attribution_capacity_ok"] is False


def test_missing_database_is_reported_not_faked(tmp_path: Path) -> None:
    report = capacity_report(tmp_path / "absent.db")
    assert report["status"] == "NO_DATA"
    assert "verdict" not in report
