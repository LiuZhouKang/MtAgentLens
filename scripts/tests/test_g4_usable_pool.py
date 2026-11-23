# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 usable-pool measurement.

The pool was previously bounded by a heuristic (§99's "only Network resources mint
evidence") that §113 refuted. This tool measures it from captured databases instead.
"""
from __future__ import annotations

import sqlite3
from pathlib import Path

from scripts.evaluation.g4_usable_pool import pool_report


def _db(tmp_path: Path, name: str, evidence: int) -> Path:
    path = tmp_path / name
    conn = sqlite3.connect(path)
    conn.execute("CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY)")
    conn.execute("CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER)")
    conn.execute("INSERT INTO runs VALUES ('r-1', 12345)")
    for i in range(evidence):
        conn.execute("INSERT INTO correlation_evidence VALUES (?)", (f"e-{i}",))
    conn.commit()
    conn.close()
    return path


def test_usable_rate_counts_only_decidable_captures(tmp_path: Path) -> None:
    """Mirrors the measured sample: 12 with evidence, 3 without."""
    captures = {
        f"ok-{i}": _db(tmp_path, f"ok-{i}.db", 100 + i) for i in range(12)
    }
    captures.update({f"zero-{i}": _db(tmp_path, f"zero-{i}.db", 0) for i in range(3)})

    report = pool_report(captures)

    assert report["status"] == "COMPUTED"
    assert report["sampled"] == 15
    assert report["decidable"] == 15
    assert report["with_evidence"] == 12
    assert report["zero_evidence"] == 3
    assert report["usable_rate"] == 0.8


def test_unreadable_capture_does_not_enter_the_denominator(tmp_path: Path) -> None:
    """A failed capture says nothing about the scenario; counting it would bias the
    rate downward."""
    captures = {
        "good": _db(tmp_path, "good.db", 50),
        "broken": tmp_path / "absent.db",
    }

    report = pool_report(captures)
    assert report["unreadable"] == 1
    assert report["decidable"] == 1
    assert report["with_evidence"] == 1
    assert report["usable_rate"] == 1.0


def test_zero_evidence_is_not_reported_as_unusable(tmp_path: Path) -> None:
    """A single zero-evidence capture is a sample, not a verdict (§101).

    Retention keeps only evidence cited by a claim and the claim mix varies per run,
    so the report must keep the row and say so rather than marking the scenario dead.
    """
    report = pool_report({"flaky": _db(tmp_path, "flaky.db", 0)})
    row = report["rows"][0]
    assert row["status"] == "NO_EVIDENCE"
    assert report["zero_evidence"] == 1
    assert "not a verdict" in report["note"]


def test_empty_input_is_reported_not_faked(tmp_path: Path) -> None:
    report = pool_report({})
    assert report["status"] == "NO_DATA"
    assert report["usable_rate"] == 0.0


def test_unfinalized_capture_is_excluded_from_the_denominator(tmp_path: Path) -> None:
    """A capture still filling reads as 0 evidence, which would look like a failure.

    §123: the same database reported 0 and then 5,341 rows. Counting the early
    reading as "no evidence" biases the usable rate downward, so an unfinished
    capture must be excluded and reported separately rather than counted as a zero.
    """
    path = tmp_path / "live.db"
    conn = sqlite3.connect(path)
    conn.execute("CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY)")
    conn.execute("CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER)")
    conn.execute("INSERT INTO runs VALUES ('r-1', NULL)")  # still running
    conn.commit()
    conn.close()

    report = pool_report({"live": path})

    assert report["incomplete"] == 1
    assert report["unreadable"] == 0
    assert report["zero_evidence"] == 0, (
        "an unfinished capture is not a zero-evidence capture"
    )
    assert report["decidable"] == 0
    assert report["status"] == "NO_DATA"
    assert report["rows"][0]["status"] == "INCOMPLETE"
    assert report["rows"][0]["reason"] == "run_not_finalized:r-1"


def test_incomplete_and_zero_evidence_are_distinguished(tmp_path: Path) -> None:
    """Both look like 0 rows, but only one is a real measurement."""
    finished_zero = _db(tmp_path, "finished.db", 0)
    live = tmp_path / "live.db"
    conn = sqlite3.connect(live)
    conn.execute("CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY)")
    conn.execute("CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER)")
    conn.execute("INSERT INTO runs VALUES ('r-1', NULL)")
    conn.commit()
    conn.close()

    report = pool_report({"finished": finished_zero, "live": live})

    assert report["zero_evidence"] == 1
    assert report["incomplete"] == 1
    assert report["decidable"] == 1, "only the finished capture is decidable"
