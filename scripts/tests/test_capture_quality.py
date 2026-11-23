# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the capture-quality gate.

Three independent failures each made a capture unusable during the G4 investigation,
and each was invisible to the checks that existed at the time:

- unfinalized runs (§124: my own timeout truncated 1 capture in 5);
- dropped events (DIAGNOSIS.md: 55.0% ringbuf_full loss on atlas, 2026-10-25);
- dangling evidence references (§118).

A capture that fails one of these measures the capture, not the system.
"""
from __future__ import annotations

import json
import sqlite3
from pathlib import Path

from scripts.evaluation.capture_quality import quality_report


def _db(
    tmp_path: Path,
    *,
    ended_at_ns=12345,
    claims: list[list[str]] | None = None,
    stored: list[str] | None = None,
) -> Path:
    path = tmp_path / "capture.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER);
        CREATE TABLE responsibility_claims (
            claim_id TEXT PRIMARY KEY, evidence_refs_json TEXT
        );
        CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY);
        CREATE TABLE evidence_refinements (
            refinement_id INTEGER PRIMARY KEY,
            phase1_evidence_id TEXT,
            phase2_evidence_id TEXT
        );
        """
    )
    conn.execute("INSERT INTO runs VALUES ('r-1', ?)", (ended_at_ns,))
    for index, refs in enumerate(claims or []):
        conn.execute(
            "INSERT INTO responsibility_claims VALUES (?, ?)",
            (f"c-{index}", json.dumps(refs)),
        )
    for evidence_id in stored or []:
        conn.execute("INSERT INTO correlation_evidence VALUES (?)", (evidence_id,))
    conn.commit()
    conn.close()
    return path


def _log(tmp_path: Path, stats: dict | None) -> Path:
    path = tmp_path / "collector.log"
    if stats is None:
        path.write_text("no stats here\n", encoding="utf-8")
    else:
        path.write_text(
            "PROCESS_RINGBUF_STATS" + json.dumps(stats) + "\n", encoding="utf-8"
        )
    return path


def _clean_stats() -> dict:
    return {
        "dropped_events": 0,
        "ringbuf_full_dropped": 0,
        "pending_table_dropped": 0,
        "user_read_dropped": 0,
        "send_meta_dropped": 0,
        "rate_limit_drops": 0,
        "aggregation_table_full": 0,
    }


def test_all_three_checks_passing_is_usable(tmp_path: Path) -> None:
    db = _db(tmp_path, claims=[["e-1"]], stored=["e-1"])
    log = _log(tmp_path, _clean_stats())

    report = quality_report(db, log)

    assert report["verdict"] == "usable"
    assert report["failed"] == []
    assert report["unknown"] == []
    assert report["dropped_events_total"] == 0


def test_unfinalized_run_is_unusable(tmp_path: Path) -> None:
    """A killed collector still leaves a readable database (§124)."""
    db = _db(tmp_path, ended_at_ns=None, claims=[["e-1"]], stored=["e-1"])
    log = _log(tmp_path, _clean_stats())

    report = quality_report(db, log)

    assert report["verdict"] == "unusable"
    assert "finalized" in report["failed"]
    assert report["checks"]["finalized"]["detail"] == "run_not_finalized:r-1"


def test_dropped_events_are_unusable(tmp_path: Path) -> None:
    """DIAGNOSIS.md measured 55.0% ringbuf_full loss; such a capture describes
    half the run."""
    stats = _clean_stats() | {"ringbuf_full_dropped": 8699, "dropped_events": 8699}
    db = _db(tmp_path, claims=[["e-1"]], stored=["e-1"])
    log = _log(tmp_path, stats)

    report = quality_report(db, log)

    assert report["verdict"] == "unusable"
    assert "no_dropped_events" in report["failed"]
    assert report["dropped_events_total"] == 8699


def test_dangling_references_are_unusable(tmp_path: Path) -> None:
    db = _db(tmp_path, claims=[["e-1", "e-2"]], stored=["e-1"])
    log = _log(tmp_path, _clean_stats())

    report = quality_report(db, log)

    assert report["verdict"] == "unusable"
    assert "references_resolve" in report["failed"]
    assert report["checks"]["references_resolve"]["detail"]["dangling"] == 1


def test_missing_log_is_unverified_not_usable(tmp_path: Path) -> None:
    """Without the collector log the drop counters cannot be read. That is not a
    pass — an unverified capture must not be quoted as clean."""
    db = _db(tmp_path, claims=[["e-1"]], stored=["e-1"])

    report = quality_report(db, tmp_path / "absent.log")

    assert report["verdict"] == "unverified"
    assert "no_dropped_events" in report["unknown"]
    assert report["failed"] == []


def test_refinement_rows_count_as_stored_evidence(tmp_path: Path) -> None:
    """Phase-2 links live in evidence_refinements (§118), so a reference satisfied
    only there must not be reported as dangling."""
    db = _db(tmp_path, claims=[["e-1"]], stored=[])
    conn = sqlite3.connect(db)
    conn.execute(
        "INSERT INTO evidence_refinements VALUES (1, 'pending-refinement', 'e-1')"
    )
    conn.commit()
    conn.close()
    log = _log(tmp_path, _clean_stats())

    report = quality_report(db, log)
    assert report["checks"]["references_resolve"]["detail"]["dangling"] == 0
    assert report["verdict"] == "usable"


def test_missing_database_is_reported_not_faked(tmp_path: Path) -> None:
    report = quality_report(tmp_path / "absent.db")
    assert report["status"] == "NO_DATA"
    assert "verdict" not in report


def test_a_capture_whose_claims_cite_nothing_is_not_usable(tmp_path: Path) -> None:
    """ADR-0034 option B (drop phase-1 citations) would pass this check vacuously.

    `references_resolve` asks "do the cited ids exist?", so a capture where every claim
    cites nothing answers 0 dangling and reports `usable` — while no claim is backed by
    any evidence at all. That is the "make the metric green" failure mode, not a fix:
    §157 measured option A reaching a real `usable` (656 cited, 0 dangling), whereas
    option B would reach `usable` with cited=0.
    """
    db = _db(tmp_path, claims=[[]], stored=[])
    log = _log(tmp_path, _clean_stats())

    report = quality_report(db, log)

    assert report["verdict"] != "usable", (
        "claims citing no evidence must not be certified usable; otherwise dropping "
        "every citation would satisfy the gate without testing anything"
    )
    assert report["checks"]["references_resolve"]["detail"]["cited"] == 0
