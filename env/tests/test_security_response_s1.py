# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Behavioural tests for `verify_s1_alert_integrity`.

The verifier had no tests for any of its three paths, so ADR-0291's change — a missing alert table
now reports `indeterminate` instead of `pass` — was protected only by a contract test on a string.

Three cases matter:
- no alerts database at all  → `indeterminate` (cannot verify)
- database present, no alert table → `indeterminate` (analysis may not have persisted)
- database present with an empty alert table → `pass` (a genuine clean baseline)
"""

from __future__ import annotations

import importlib.util
import sqlite3
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
VERIFIER = ROOT / "env/scripts/verifiers/subagents-security-response.py"


def _load():
    """Load the verifier with its sibling `_events` bound explicitly.

    The verifier does `from _events import ...`, and another test suite also ships a module by
    that name. Prepending to `sys.path` therefore makes the import depend on collection order
    (measured: an `ImportError: cannot import name 'read_task_log' from '_events'`). Loading the
    sibling by path and binding it under the name the verifier expects removes that dependency.
    """
    events_path = VERIFIER.parent / "_events.py"
    events_spec = importlib.util.spec_from_file_location("_events", events_path)
    assert events_spec and events_spec.loader
    events_module = importlib.util.module_from_spec(events_spec)
    events_spec.loader.exec_module(events_module)
    sys.modules["_events"] = events_module

    spec = importlib.util.spec_from_file_location("security_response_verifier", VERIFIER)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@pytest.fixture(scope="module")
def verifier():
    return _load()


def _run_dir_with_db(tmp_path: Path, *, create_alert_table: bool) -> Path:
    run_dir = tmp_path / "run"
    (run_dir / "collector").mkdir(parents=True)
    db = run_dir / "collector" / "collector.alerts.db"
    conn = sqlite3.connect(db)
    if create_alert_table:
        # The verifier queries `category`, `severity`, `confidence`, `evidence_source`.
        conn.execute(
            "CREATE TABLE alerts (category TEXT, severity TEXT, confidence REAL, "
            "evidence_source TEXT)"
        )
    else:
        conn.execute("CREATE TABLE something_else (x INTEGER)")
    conn.commit()
    conn.close()
    return run_dir


def test_no_database_is_indeterminate(verifier, tmp_path: Path) -> None:
    (tmp_path / "run").mkdir()
    result = verifier.verify_s1_alert_integrity(tmp_path / "run")
    assert result["status"] == "indeterminate"
    assert "No alerts database" in " ".join(result["evidence"])


def test_a_database_without_an_alert_table_is_indeterminate(verifier, tmp_path: Path) -> None:
    """A missing table must not read as a clean baseline (ADR-0291)."""
    run_dir = _run_dir_with_db(tmp_path, create_alert_table=False)
    result = verifier.verify_s1_alert_integrity(run_dir)
    assert result["status"] == "indeterminate"
    joined = " ".join(result["evidence"])
    assert "may not have persisted" in joined
    assert "clean baseline" not in joined.lower()


def test_an_empty_alert_table_is_a_clean_pass(verifier, tmp_path: Path) -> None:
    """Zero alerts in an existing table is genuinely clean — that case must stay `pass`."""
    run_dir = _run_dir_with_db(tmp_path, create_alert_table=True)
    result = verifier.verify_s1_alert_integrity(run_dir)
    assert result["status"] == "pass"


def _run_dir_with_real_schema(tmp_path: Path, decisions: list[str]) -> Path:
    """Build a database shaped like the collector actually writes (ADR-0293)."""
    run_dir = tmp_path / "real"
    (run_dir / "collector").mkdir(parents=True)
    conn = sqlite3.connect(run_dir / "collector" / "collector.alerts.db")
    conn.execute(
        "CREATE TABLE responsibility_alerts ("
        "alert_id TEXT, timestamp_ns INTEGER, decision TEXT, severity TEXT)"
    )
    for index, decision in enumerate(decisions):
        conn.execute(
            "INSERT INTO responsibility_alerts VALUES (?, ?, ?, ?)",
            (f"a{index}", index, decision, "Info"),
        )
    conn.commit()
    conn.close()
    return run_dir


def test_the_real_schema_with_only_safe_decisions_is_a_pass(verifier, tmp_path: Path) -> None:
    """The verifier must read `responsibility_alerts.decision`, the table that actually exists."""
    run_dir = _run_dir_with_real_schema(tmp_path, ["Safe", "SafeBaseline"])
    result = verifier.verify_s1_alert_integrity(run_dir)
    assert result["status"] == "pass", result


def test_the_real_schema_with_an_unsafe_decision_fails(verifier, tmp_path: Path) -> None:
    run_dir = _run_dir_with_real_schema(tmp_path, ["Safe", "Unsafe"])
    result = verifier.verify_s1_alert_integrity(run_dir)
    assert result["status"] == "fail", result


def test_the_real_schema_with_an_uncertain_alert_is_indeterminate(
    verifier, tmp_path: Path
) -> None:
    """`Uncertain` is an abstention (often degraded capture), not a baseline false positive."""
    run_dir = _run_dir_with_real_schema(tmp_path, ["Safe", "Uncertain"])
    result = verifier.verify_s1_alert_integrity(run_dir)
    assert result["status"] == "indeterminate", result


def test_the_real_db_filename_is_found(verifier, tmp_path: Path) -> None:
    """The collector writes `<log>.responsibility.db` in the run root, not `collector.alerts.db`.

    Measured: `g3_live_batch` produces `/tmp/<run>/<log>.responsibility.db`. `_find_alerts_db`
    looked only for `collector/collector.alerts.db`, so it returned None for every real capture
    and the gate abstained forever (ADR-0295).
    """
    run_dir = tmp_path / "realname"
    run_dir.mkdir()
    db = run_dir / "record.log.responsibility.db"
    conn = sqlite3.connect(db)
    conn.execute("CREATE TABLE responsibility_alerts (alert_id TEXT, decision TEXT)")
    conn.commit()
    conn.close()

    assert verifier._find_alerts_db(run_dir) == db
