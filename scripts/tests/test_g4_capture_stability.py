# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 capture-stability diagnostic.

Four captures of one scenario gave evidence counts 0, 2634, 0, 0. A single-database
verdict therefore flips on run variance, not on collector capability, and any G4
claim resting on one capture is a sample rather than a measurement.
"""
from __future__ import annotations

import sqlite3
from pathlib import Path

from scripts.evaluation.g4_capture_stability import stability_report


def _db(tmp_path: Path, name: str, *, actions: int, claims: int, unproven: int, evidence: int) -> Path:
    path = tmp_path / name
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE actions (action_id TEXT PRIMARY KEY);
        CREATE TABLE responsibility_claims (
            claim_id TEXT PRIMARY KEY, claim_state TEXT
        );
        CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY);
        """
    )
    for index in range(actions):
        conn.execute("INSERT INTO actions VALUES (?)", (f"a-{index}",))
    for index in range(claims):
        state = "Unproven" if index < unproven else "Ambiguous"
        conn.execute("INSERT INTO responsibility_claims VALUES (?, ?)", (f"c-{index}", state))
    for index in range(evidence):
        conn.execute("INSERT INTO correlation_evidence VALUES (?)", (f"e-{index}",))
    conn.commit()
    conn.close()
    return path


def test_a_capture_without_evidence_makes_single_capture_verdicts_unusable(tmp_path: Path) -> None:
    """Mirrors the real spread: 0, 2634, 0."""
    paths = [
        _db(tmp_path, "a.db", actions=10, claims=100, unproven=90, evidence=0),
        _db(tmp_path, "b.db", actions=10, claims=20, unproven=2, evidence=2634),
        _db(tmp_path, "c.db", actions=10, claims=150, unproven=120, evidence=0),
    ]

    report = stability_report(paths)

    assert report["status"] == "COMPUTED"
    assert report["captures"] == 3
    assert report["captures_without_evidence"] == 2
    assert report["evidence_min"] == 0
    assert report["evidence_max"] == 2634
    assert report["stable"] is False
    assert report["verdict"] == "single_capture_is_not_a_measurement"


def test_consistent_captures_are_reported_as_stable(tmp_path: Path) -> None:
    """The tool must not always claim instability, or the check is vacuous."""
    paths = [
        _db(tmp_path, "a.db", actions=10, claims=20, unproven=2, evidence=100),
        _db(tmp_path, "b.db", actions=10, claims=20, unproven=2, evidence=120),
    ]

    report = stability_report(paths)
    assert report["captures_without_evidence"] == 0
    assert report["stable"] is True
    assert report["verdict"] == "captures_are_consistent"


def test_unproven_share_is_reported_per_capture(tmp_path: Path) -> None:
    """The mechanism is visible in the rows: Unproven claims cite nothing, so their
    share predicts evidence loss."""
    paths = [_db(tmp_path, "a.db", actions=5, claims=100, unproven=57, evidence=0)]

    report = stability_report(paths)
    row = report["rows"][0]
    assert row["unproven_claims"] == 57
    assert row["unproven_share"] == 0.57


def test_no_readable_databases_is_reported_not_faked(tmp_path: Path) -> None:
    report = stability_report([tmp_path / "absent.db"])
    assert report["status"] == "NO_DATA"
    assert "verdict" not in report
