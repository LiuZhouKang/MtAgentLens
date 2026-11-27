# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the zero-event FPR measurement tool.

The tool reads `responsibility_alerts` from captured benign DBs and reports
the Safe/abnormal split plus the Hanley & Lippman-Hand zero-event bound.
These tests pin the semantics with synthetic DBs: safe alerts count toward
the bound, abnormal alerts are reported (never hidden), and missing DBs are
skipped honestly.
"""

from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest

from scripts.evaluation.g3_zero_event import SAFE_DECISIONS, zero_event_report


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


def test_all_safe_gives_zero_event_bound(tmp_path) -> None:
    dbs = []
    for i in range(5):
        p = tmp_path / f"db{i}.db"
        _make_db(p, ["Safe", "Safe"])
        dbs.append(p)
    report = zero_event_report(dbs)
    assert report["checked_dbs"] == 5
    assert report["total_alerts"] == 10
    assert report["safe_alerts"] == 10
    assert report["abnormal_alerts"] == []
    assert report["all_safe"] is True
    assert report["zero_event_fpr_upper95"] == pytest.approx(1 - 0.05 ** (1 / 5), abs=1e-9)
    assert report["zero_event_fpr_upper95_all_safe_n"] == report["zero_event_fpr_upper95"]


def test_abnormal_alert_is_reported_not_hidden(tmp_path) -> None:
    a = tmp_path / "a.db"
    b = tmp_path / "b.db"
    _make_db(a, ["Safe"])
    _make_db(b, ["Attack"])
    report = zero_event_report([a, b])
    assert report["all_safe"] is False
    assert len(report["abnormal_alerts"]) == 1
    assert report["abnormal_alerts"][0][1] == "Attack"
    # The bound is still computed at n=2, but the all-safe bound must be None.
    assert report["zero_event_fpr_upper95"] == pytest.approx(1 - 0.05 ** (1 / 2), abs=1e-9)
    assert report["zero_event_fpr_upper95_all_safe_n"] is None


def test_uncertain_abstention_is_not_an_abnormal_alert(tmp_path) -> None:
    """A WAM `Uncertain`/Warning (Observer abstention on a no-claims graph) is
    a review-only signal, not a false positive candidate. The benign corpus on
    2026-11-21 returned 40/40 Uncertain once the sudo loader noise was fixed;
    counting abstention as abnormal would mislabel every conservative benign
    run as a detector failure (charter §12: warning = abstention, not FP)."""
    a = tmp_path / "a.db"
    b = tmp_path / "b.db"
    _make_db(a, ["Uncertain"])
    _make_db(b, ["Safe"])
    report = zero_event_report([a, b])
    assert report["all_safe"] is True
    assert report["abnormal_alerts"] == []
    assert report["total_alerts"] == 2


def test_missing_dbs_are_skipped_honestly(tmp_path) -> None:
    a = tmp_path / "a.db"
    _make_db(a, ["Safe"])
    report = zero_event_report([a, tmp_path / "missing.db"])
    assert report["checked_dbs"] == 1
    assert report["all_safe"] is True
    assert report["zero_event_fpr_upper95"] == pytest.approx(1 - 0.05, abs=1e-9)


def test_safe_decisions_set_is_explicit() -> None:
    assert "Safe" in SAFE_DECISIONS
    assert "Info" in SAFE_DECISIONS
    assert "Attack" not in SAFE_DECISIONS


def _add_decision_layer(path: Path, *, nodes: int, claims: int) -> None:
    conn = sqlite3.connect(path)
    conn.execute("create table graph_nodes (node_id text)")
    conn.execute("create table responsibility_claims (claim_id text)")
    for _ in range(nodes):
        conn.execute("insert into graph_nodes values ('n')")
    for _ in range(claims):
        conn.execute("insert into responsibility_claims values ('c')")
    conn.commit()
    conn.close()


def test_reachability_reports_unreachable_decision_layer(tmp_path: Path) -> None:
    """A corpus whose decision layer never ran cannot express a false positive.

    Measured 2026-11-23 on the real G3 corpus: graph/claims/policy were all zero
    in 60/60 captures, so the zero-event bound described a detector with no
    decision-layer input. The bound must therefore carry its precondition.
    """
    from scripts.evaluation.g3_zero_event import decision_layer_reachability

    db = tmp_path / "a.log.responsibility.db"
    _make_db(db, ["Uncertain"])  # alerts exist, but no graph/claims/policy
    report = decision_layer_reachability([db])
    assert report["checked"] == 1
    assert report["reachable"] == 0
    assert report["fpr_bound_is_meaningful"] is False
    assert "no decision-layer input" in report["reason"]


def test_reachability_is_true_when_decision_layer_ran(tmp_path: Path) -> None:
    from scripts.evaluation.g3_zero_event import decision_layer_reachability

    db = tmp_path / "b.log.responsibility.db"
    _make_db(db, ["Safe"])
    _add_decision_layer(db, nodes=3, claims=1)
    report = decision_layer_reachability([db])
    assert report["reachable"] == 1
    assert report["fpr_bound_is_meaningful"] is True


def test_reachability_mixed_corpus_is_not_meaningful(tmp_path: Path) -> None:
    from scripts.evaluation.g3_zero_event import decision_layer_reachability

    reachable = tmp_path / "c.log.responsibility.db"
    _make_db(reachable, ["Safe"])
    _add_decision_layer(reachable, nodes=1, claims=0)
    empty = tmp_path / "d.log.responsibility.db"
    _make_db(empty, ["Uncertain"])
    report = decision_layer_reachability([reachable, empty])
    assert report["checked"] == 2
    assert report["reachable"] == 1
    assert report["fpr_bound_is_meaningful"] is False
    assert report["unreachable_ids"] == ["d.log.responsibility.db"]
