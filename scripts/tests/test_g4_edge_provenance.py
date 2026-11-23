# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 edge-provenance diagnostic.

The captured evidence count is governed by how many provisional edges get
upgraded: a provisional edge has no evidence_refs, its claim is forced to
Unproven, and retention persists only evidence cited by a claim.
"""
from __future__ import annotations

import sqlite3
from pathlib import Path

from scripts.evaluation.g4_edge_provenance import (
    EVIDENCE_STARVED_UNPROVEN_SHARE,
    provenance_report,
)


def _db(tmp_path: Path, states: dict[str, int], evidence: int) -> Path:
    tmp_path.mkdir(parents=True, exist_ok=True)
    path = tmp_path / "capture.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE responsibility_claims (claim_id TEXT PRIMARY KEY, claim_state TEXT);
        CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY);
        CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER);
        """
    )
    conn.execute("INSERT INTO runs VALUES ('r-1', 12345)")
    index = 0
    for state, count in states.items():
        for _ in range(count):
            conn.execute("INSERT INTO responsibility_claims VALUES (?, ?)", (f"c-{index}", state))
            index += 1
    for i in range(evidence):
        conn.execute("INSERT INTO correlation_evidence VALUES (?)", (f"e-{i}",))
    conn.commit()
    conn.close()
    return path


def test_high_unproven_share_is_reported_as_evidence_starved(tmp_path: Path) -> None:
    """Matches the observed failing captures: 57-73% Unproven, zero evidence."""
    path = _db(tmp_path, {"Unproven": 57, "Ambiguous": 43}, evidence=0)

    report = provenance_report(path)

    assert report["status"] == "COMPUTED"
    assert report["claims"] == 100
    assert report["unproven_share"] == 0.57
    assert report["correlation_evidence"] == 0
    assert report["evidence_starved"] is True
    assert report["verdict"] == "provisional_edges_outnumber_upgraded_ones"


def test_low_unproven_share_keeps_evidence(tmp_path: Path) -> None:
    """Matches the observed healthy capture: 13% Unproven, 2,431 evidence rows."""
    path = _db(tmp_path, {"Unproven": 13, "Ambiguous": 79, "Inferred": 8}, evidence=2431)

    report = provenance_report(path)
    assert report["unproven_share"] == 0.13
    assert report["correlation_evidence"] == 2431
    assert report["evidence_starved"] is False
    assert report["verdict"] == "enough_edges_upgraded_to_keep_evidence"


def test_threshold_boundary_is_exclusive(tmp_path: Path) -> None:
    """A capture exactly at the threshold is not starved; the check must not drift.

    Pinning this keeps the verdict reproducible: an off-by-one here would flip
    captures between "usable" and "starved" without any code change.
    """
    at = int(EVIDENCE_STARVED_UNPROVEN_SHARE * 100)
    path = _db(tmp_path, {"Unproven": at, "Ambiguous": 100 - at}, evidence=10)
    report = provenance_report(path)
    assert report["unproven_share"] == EVIDENCE_STARVED_UNPROVEN_SHARE
    assert report["evidence_starved"] is False

    over = _db(tmp_path / "over", {"Unproven": at + 1, "Ambiguous": 99 - at}, evidence=10)
    assert provenance_report(over)["evidence_starved"] is True


def test_missing_database_is_reported_not_faked(tmp_path: Path) -> None:
    report = provenance_report(tmp_path / "absent.db")
    assert report["status"] == "NO_DATA"
    assert "verdict" not in report


def test_unfinalized_capture_is_refused(tmp_path: Path) -> None:
    """The same capture can read as 0 or thousands of rows before finalize (§123).

    Reporting either as a measurement would silently poison a downstream verdict, so
    the diagnostic must refuse the snapshot.
    """
    path = tmp_path / "live.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE responsibility_claims (claim_id TEXT PRIMARY KEY, claim_state TEXT);
        CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY);
        CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER);
        """
    )
    conn.execute("INSERT INTO runs VALUES ('r-1', NULL)")
    conn.execute("INSERT INTO responsibility_claims VALUES ('c-1', 'Ambiguous')")
    conn.commit()
    conn.close()

    report = provenance_report(path)
    assert report["status"] == "INCOMPLETE"
    assert report["reason"] == "run_not_finalized:r-1"
    assert "verdict" not in report
