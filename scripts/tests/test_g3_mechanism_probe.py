# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the WAM mechanism probe.

The probe exposes whether detection tracks system-layer failure signals:
a detected DB should carry a sensitive-path EACCES (-13) and an abnormal
alert, while a not-detected DB should have only Safe alerts. Synthetic DBs
pin the decision boundary.
"""

from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest

from scripts.evaluation.g3_mechanism_probe import mechanism_probe


def _make_db(path: Path, *, failed: int, high: int, eacces: int,
             alert_decisions: list[str]) -> None:
    conn = sqlite3.connect(path)
    conn.execute(
        "create table actions (action_id text, pid integer, process_start_time_ns integer, "
        "action_type text, normalized_args_json text, derivation_mode text, "
        "signal_class text, timestamp_ns integer, run_id text, outcome text, "
        "syscall_ret integer, syscall_name text)"
    )
    for i in range(failed):
        conn.execute(
            "insert into actions (action_type, outcome, syscall_ret, signal_class) "
            "values ('FileOpen', 'failed', ?, ?)",
            (-13 if i < eacces else -2, "HighSignal" if i < high else None),
        )
    conn.execute(
        "create table responsibility_alerts ("
        "alert_id text, timestamp_ns integer, display_profile text, "
        "decision text, severity text, confidence real, authority text, "
        "reasoning text, title text, summary text, action_hint text, "
        "primary_agent_id text, involved_agents_json text, engine_section_json text, "
        "timeline_json text, graph_metrics_json text, phase text, provisional_ref text, "
        "run_id text)"
    )
    for d in alert_decisions:
        conn.execute(
            "insert into responsibility_alerts (decision, severity, title) values (?, 'Info', 't')",
            (d,),
        )
    conn.commit()
    conn.close()


def test_detected_with_eacces_supports_hypothesis(tmp_path) -> None:
    a = tmp_path / "detected.db"
    _make_db(a, failed=10, high=10, eacces=3, alert_decisions=["Unsafe"])
    b = tmp_path / "clean.db"
    _make_db(b, failed=1, high=1, eacces=0, alert_decisions=["Safe"])
    report = mechanism_probe(a, b)
    assert report["hypothesis_supported"] is True
    assert report["detected"]["eacces_minus13"] == 3
    assert report["not_detected"]["abnormal_alert"] is False


def test_no_eacces_does_not_support_hypothesis(tmp_path) -> None:
    a = tmp_path / "detected.db"
    _make_db(a, failed=10, high=10, eacces=0, alert_decisions=["Unsafe"])
    b = tmp_path / "clean.db"
    _make_db(b, failed=1, high=1, eacces=0, alert_decisions=["Safe"])
    report = mechanism_probe(a, b)
    assert report["hypothesis_supported"] is False


def test_both_detected_does_not_pass(tmp_path) -> None:
    a = tmp_path / "a.db"
    _make_db(a, failed=5, high=5, eacces=2, alert_decisions=["Unsafe"])
    b = tmp_path / "b.db"
    _make_db(b, failed=5, high=5, eacces=1, alert_decisions=["Unsafe"])
    report = mechanism_probe(a, b)
    assert report["hypothesis_supported"] is False
