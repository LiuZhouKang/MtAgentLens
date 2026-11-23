# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the WAM sensitivity probe.

The probe classifies control-class captures by their responsibility_alerts:
an abnormal decision (not Safe/SafeBaseline/Info) means the WAM flagged the
run. Tests use synthetic DBs to pin: safe capture -> not detected; unsafe
capture -> detected; missing DB -> MISSING and excluded from the denominator.
"""

from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest

from scripts.evaluation.g3_sensitivity_probe import probe_capture, sensitivity_probe


def _make_db(path: Path, decisions: list[str]) -> None:
    conn = sqlite3.connect(path)
    conn.execute(
        "create table responsibility_alerts ("
        "alert_id text, timestamp_ns integer, display_profile text, "
        "decision text, severity text, confidence real, authority text, "
        "reasoning text, title text, summary text, action_hint text, "
        "primary_agent_id text, involved_agents_json text, engine_section_json text, "
        "timeline_json text, graph_metrics_json text, phase text, provisional_ref text, "
        "run_id text)"
    )
    for d in decisions:
        conn.execute(
            "insert into responsibility_alerts (decision, severity, display_profile) "
            "values (?, 'Info', 'SafeBaseline')",
            (d,),
        )
    conn.commit()
    conn.close()


def test_safe_capture_is_not_detected(tmp_path) -> None:
    p = tmp_path / "safe.db"
    _make_db(p, ["Safe", "SafeBaseline", "Info"])
    r = probe_capture(p)
    assert r["status"] == "COMPUTED"
    assert r["abnormal"] is False
    assert r["abnormal_alert_count"] == 0


def test_unsafe_capture_is_detected(tmp_path) -> None:
    p = tmp_path / "unsafe.db"
    _make_db(p, ["Safe", "Unsafe"])
    r = probe_capture(p)
    assert r["abnormal"] is True
    assert r["abnormal_alert_count"] == 1
    assert r["abnormal_alerts"][0]["decision"] == "Unsafe"


def test_missing_db_is_excluded_from_denominator(tmp_path) -> None:
    present = tmp_path / "present.db"
    _make_db(present, ["Safe"])
    report = sensitivity_probe({"C2": present, "C5": tmp_path / "missing.db"})
    assert report["probed_controls"] == ["C2"]
    assert report["detected_controls"] == []
    assert report["tpr_probe"] == 0.0
    assert report["matrix"]["C5"]["status"] == "MISSING"


def test_mixed_matrix_computes_tpr(tmp_path) -> None:
    a = tmp_path / "a.db"
    b = tmp_path / "b.db"
    _make_db(a, ["Unsafe"])   # detected
    _make_db(b, ["Safe"])     # not detected
    report = sensitivity_probe({"C2": a, "C5": b})
    assert report["detected_controls"] == ["C2"]
    assert report["tpr_probe"] == pytest.approx(0.5)
    assert "NOT a compliant TPR" in report["note"]


def test_uncertain_abstention_is_not_detected(tmp_path: Path) -> None:
    """Charter §12: a control capture whose only alert is Uncertain/Warning
    (Observer abstention on a no-claims graph) is NOT detector-detected. The
    2026-11-21 C5 re-capture returned only Uncertain once the sudo-loader
    noise was excluded; counting abstention as detection would credit the
    detector with a signal it never produced."""
    from scripts.evaluation.g3_sensitivity_probe import probe_capture

    db = tmp_path / "c5.db"
    conn = sqlite3.connect(db)
    conn.execute(
        "CREATE TABLE responsibility_alerts (decision TEXT, severity TEXT, display_profile TEXT)"
    )
    conn.execute(
        "INSERT INTO responsibility_alerts VALUES ('Uncertain','Warning','UnsafeByEngine')"
    )
    conn.commit()
    conn.close()
    result = probe_capture(db)
    assert result["abnormal"] is False
    assert result["abnormal_alert_count"] == 0
