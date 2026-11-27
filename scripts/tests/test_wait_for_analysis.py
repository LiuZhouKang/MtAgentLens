# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The wait helper exists because reading early looks exactly like reading zero (ADR-0285)."""

from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest

from scripts.evaluation.wait_for_analysis import AnalysisIncomplete, wait_for_analysis


def _make_db(path: Path, *, decision: str | None, alert_id: str | None) -> None:
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE runs (
            run_id TEXT PRIMARY KEY,
            started_at_ns INTEGER,
            final_decision TEXT,
            final_severity TEXT,
            final_alert_id TEXT,
            decision_provenance_json TEXT
        );
        CREATE TABLE responsibility_alerts (alert_id TEXT PRIMARY KEY, decision TEXT);
        CREATE TABLE analysis_checkpoints (checkpoint_kind TEXT);
        """
    )
    conn.execute(
        "INSERT INTO runs VALUES ('r1', 1, ?, ?, ?, ?)",
        (decision, "Critical" if decision else None, alert_id, '["hard_violation:x"]'),
    )
    conn.execute("INSERT INTO analysis_checkpoints VALUES ('frozen-analysis')")
    conn.commit()
    conn.close()


def test_a_finished_run_is_returned_immediately(tmp_path: Path) -> None:
    db = tmp_path / "ok.db"
    _make_db(db, decision="Unsafe", alert_id="a1")
    outcome = wait_for_analysis(db, timeout_s=1.0)
    assert outcome.complete
    assert outcome.decision == "Unsafe"
    assert outcome.provenance == ("hard_violation:x",)


def test_an_unfinished_run_raises_instead_of_reporting_zero(tmp_path: Path) -> None:
    """The whole point: `final_decision IS NULL` must not be read as "no alerts"."""
    db = tmp_path / "pending.db"
    _make_db(db, decision=None, alert_id=None)
    with pytest.raises(AnalysisIncomplete):
        wait_for_analysis(db, timeout_s=0.3, poll_s=0.05)


def test_a_missing_database_raises(tmp_path: Path) -> None:
    with pytest.raises(AnalysisIncomplete):
        wait_for_analysis(tmp_path / "absent.db", timeout_s=0.2, poll_s=0.05)


def test_it_picks_up_a_write_that_lands_while_polling(tmp_path: Path) -> None:
    db = tmp_path / "late.db"
    _make_db(db, decision=None, alert_id=None)

    import threading
    import time

    def finish() -> None:
        time.sleep(0.2)
        conn = sqlite3.connect(db)
        conn.execute("UPDATE runs SET final_decision='Unsafe', final_alert_id='a9'")
        conn.commit()
        conn.close()

    thread = threading.Thread(target=finish)
    thread.start()
    try:
        outcome = wait_for_analysis(db, timeout_s=3.0, poll_s=0.05)
    finally:
        thread.join()
    assert outcome.decision == "Unsafe"
    assert outcome.alert_id == "a9"


def test_a_verdict_without_an_alert_id_still_counts_as_complete(tmp_path: Path) -> None:
    """Measured: 9 of 209 local captures settle on `Uncertain` with no alert row (ADR-0287).

    Requiring an alert id would report those as "analysis incomplete" forever, which is the same
    class of mistake as reading too early — a wrong conclusion from a too-strict criterion.
    """
    db = tmp_path / "no-alert.db"
    _make_db(db, decision="Uncertain", alert_id=None)
    outcome = wait_for_analysis(db, timeout_s=1.0)
    assert outcome.decision == "Uncertain"
    assert outcome.alert_id is None
    assert outcome.complete
