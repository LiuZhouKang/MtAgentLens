"""A structurally valid database can still be an unfinished run.

`_verify_database_integrity` runs `PRAGMA integrity_check` and
`PRAGMA foreign_key_check`, so a database that is a perfectly valid SQLite file
passes even when the collector was killed before Phase 2 finished. §124 measured
exactly that: one capture out of five ended with `runs.ended_at_ns = NULL` and zero
`correlation_evidence` rows, and nothing in the run output said so.

Every downstream analysis assumed "the database exists" meant "the run completed".
These tests pin the missing check: finalization must be verified explicitly.
"""
import sqlite3
from pathlib import Path
from types import SimpleNamespace

from mtagentlens_benchmark.engine import collector_manager


def _manager_with_db(tmp_path: Path, ended_at_ns):
    manager = collector_manager.CollectorManager(SimpleNamespace(root=tmp_path))
    manager._output_dir = tmp_path
    db = manager.database_path
    conn = sqlite3.connect(db)
    conn.execute("CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER)")
    conn.execute("INSERT INTO runs VALUES ('r-1', ?)", (ended_at_ns,))
    conn.commit()
    conn.close()
    return manager


def test_unfinished_run_is_reported(tmp_path, capsys):
    """`ended_at_ns = NULL` means Phase 2 never finished writing."""
    manager = _manager_with_db(tmp_path, None)

    manager._verify_database_integrity()

    captured = capsys.readouterr()
    assert "not finalized" in captured.out.lower() or "not finalized" in captured.err.lower(), (
        "an unfinished run must be reported; a valid SQLite file is not proof the run "
        "completed (a killed collector still leaves a readable database)"
    )


def test_finished_run_is_not_reported_as_unfinished(tmp_path, capsys):
    """The inverse must hold, or every healthy capture would warn."""
    manager = _manager_with_db(tmp_path, 1795044956989424215)

    manager._verify_database_integrity()

    captured = capsys.readouterr()
    combined = (captured.out + captured.err).lower()
    assert "not finalized" not in combined
