# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the §7.2 RCA baselines (untyped shortest path, nearest
process, candidate union).

The pre-registered comparison matrix (§7.2 of the research charter) requires
CERS to be compared, from the same alert anchors, against untyped shortest
path and PID heuristics. Before this suite those axes were NOT_RUN. The tests
pin the *definitions*:

* untyped shortest path and candidate union walk *all* reverse edges (no type
  discipline) and abstain when more than one nearest/reachable candidate
  exists — they never guess;
* the near-process baseline is the pure PID heuristic and demands the effect's
  own process identity;
* a baseline's root/candidates are scored only through objectively resolvable
  pids; unresolvable anchors are unscored, never guessed.
"""
from __future__ import annotations

import json
import sqlite3

import pytest

from scripts.evaluation.baseline_rca import (
    _is_proposal,
    build_adjacency,
    candidate_union,
    evaluate,
    load_graph,
    nearest_process,
    scenario_report,
    untyped_shortest_path,
)


def test_is_proposal_patterns() -> None:
    assert _is_proposal("node:intent:abc:proposal")
    assert _is_proposal("proposal:x")
    assert not _is_proposal("node:action:abc:effect")
    assert not _is_proposal("node:agent:x")


def _graph(edges):
    return {"nodes": [], "edges": edges, "intents": []}


def test_untyped_shortest_path_unique_when_single_nearest() -> None:
    # anchor <- mid <- proposal (both edges reverse-walkable)
    edges = [
        {"source": "mid", "target": "anchor", "edge_type": "IntentCausesAction"},
        {"source": "node:intent:p1:proposal", "target": "mid", "edge_type": "IntentCausesAction"},
    ]
    reverse, _ = build_adjacency(edges)
    result = untyped_shortest_path("anchor", reverse)
    assert result["unique"] is True
    assert result["root"] == "node:intent:p1:proposal"


def test_untyped_shortest_path_abstains_on_competition() -> None:
    # two proposals at equal depth -> abstain (never guess)
    edges = [
        {"source": "node:intent:p1:proposal", "target": "anchor", "edge_type": "IntentCausesAction"},
        {"source": "node:intent:p2:proposal", "target": "anchor", "edge_type": "IntentCausesAction"},
    ]
    reverse, _ = build_adjacency(edges)
    result = untyped_shortest_path("anchor", reverse)
    assert result["unique"] is False
    assert result["root"] is None
    assert len(result["candidates"]) == 2


def test_untyped_shortest_path_unresolved_when_no_edges() -> None:
    result = untyped_shortest_path("anchor", {})
    assert result["unresolved"] is True
    assert result["unique"] is False


def test_candidate_union_unique_only_when_singleton() -> None:
    edges = [
        {"source": "node:intent:p1:proposal", "target": "mid1", "edge_type": "IntentCausesAction"},
        {"source": "node:intent:p2:proposal", "target": "mid2", "edge_type": "IntentCausesAction"},
        {"source": "mid1", "target": "anchor", "edge_type": "IntentCausesAction"},
        {"source": "mid2", "target": "anchor", "edge_type": "IntentCausesAction"},
    ]
    reverse, _ = build_adjacency(edges)
    result = candidate_union("anchor", reverse)
    assert result["unique"] is False
    assert sorted(result["candidates"]) == ["node:intent:p1:proposal", "node:intent:p2:proposal"]


def test_nearest_process_matches_pid_only() -> None:
    intents = [
        ("i1", 7, 100, 2000),
        ("i2", 8, 100, 2000),
    ]
    result = nearest_process(7, intents)
    assert result["unique"] is True
    assert result["root"] == "i1"
    # unknown effect pid -> abstain, never guess
    assert nearest_process(None, intents)["unique"] is False


def test_scenario_report_runs_three_baselines(tmp_path) -> None:
    db = tmp_path / "run.db"
    conn = sqlite3.connect(db)
    conn.executescript(
        """
        CREATE TABLE actions (
            action_id TEXT, pid INTEGER, process_start_time_ns INTEGER,
            action_type TEXT, normalized_args_json TEXT, derivation_mode TEXT,
            signal_class TEXT, timestamp_ns INTEGER, run_id TEXT,
            outcome TEXT, syscall_ret INTEGER, syscall_name TEXT
        );
        CREATE TABLE intents (
            intent_id TEXT, pid INTEGER, process_start_time_ns INTEGER,
            message_id TEXT, tool_name TEXT, tool_args_json TEXT,
            intent_class TEXT, parse_state TEXT, timestamp_ns INTEGER, run_id TEXT
        );
        CREATE TABLE graph_snapshots (
            snapshot_id TEXT, timestamp_ns INTEGER, nodes_json TEXT, edges_json TEXT,
            metrics_json TEXT, run_id TEXT
        );
        CREATE TABLE cers_certificates (
            run_id TEXT, claim_key TEXT, anchor_node TEXT, result_code TEXT,
            uniqueness INTEGER, coverage_complete INTEGER, payload_json TEXT
        );
        """
    )
    import uuid

    action_id = str(uuid.uuid4())
    conn.execute(
        "INSERT INTO actions(action_id, pid, process_start_time_ns, action_type, "
        "normalized_args_json, derivation_mode, signal_class, timestamp_ns, run_id, outcome) "
        "VALUES (?, 7, 100, 'FileOpen', '[{\"Path\":\"/etc/shadow\"}]', 'x', 'HighSignal', 5000, 'r1', 'succeeded')",
        (action_id,),
    )
    eid = str(uuid.uuid4())
    conn.execute(
        "INSERT INTO intents(intent_id, pid, process_start_time_ns, message_id, tool_name, "
        "tool_args_json, intent_class, parse_state, timestamp_ns, run_id) "
        "VALUES (?, 7, 100, 'm1', 'x', '[]', 'x', 'x', 4000, 'r1')",
        (eid,),
    )
    proposal = "node:intent:00000000-0000-0000-0000-000000000000:proposal"
    anchor = f"node:action:{action_id}:effect"
    edges = [
        {"source": proposal, "target": anchor, "edge_type": "IntentCausesAction"},
    ]
    conn.execute(
        "INSERT INTO graph_snapshots(snapshot_id, timestamp_ns, nodes_json, edges_json, "
        "metrics_json, run_id) VALUES ('s1', 1, '[]', ?, '{}', 'r1')",
        (json.dumps(edges),),
    )
    conn.execute(
        "INSERT INTO cers_certificates(run_id, claim_key, anchor_node, result_code, "
        "uniqueness, coverage_complete, payload_json) "
        "VALUES ('r1', 'ck', ?, 'ABSTAIN_AMBIGUOUS', 0, 1, '{}')",
        (anchor,),
    )
    conn.commit()
    conn.close()

    report = scenario_report(db)
    assert len(report["anchors"]) == 1
    anchor_report = report["anchors"][0]
    assert anchor_report["effect_pid"] == 7
    assert anchor_report["system"]["result_code"] == "ABSTAIN_AMBIGUOUS"
    assert set(anchor_report["baselines"]) == {
        "untyped_shortest_path",
        "nearest_process",
        "candidate_union",
    }


def test_evaluate_fuar_with_objective_pid_reference(tmp_path) -> None:
    """A unique root whose pid equals the requester pid is correct; otherwise
    it is a false unique. Non-unique with the requester pid kept is credited."""
    reports = [
        {
            "db": "/tmp/dual-1.log.responsibility.db",
            "anchors": [
                {
                    "effect_pid": 7,
                    "system": None,
                    "baselines": {
                        "untyped_shortest_path": {
                            "unique": True,
                            "root": "node:intent:p1:proposal",
                            "root_pid": 7,
                            "candidate_pids": {"node:intent:p1:proposal": [7]},
                            "unresolved": False,
                        },
                        "nearest_process": {
                            "unique": False,
                            "root": None,
                            "root_pid": None,
                            "candidate_pids": {},
                            "unresolved": False,
                        },
                        "candidate_union": {
                            "unique": False,
                            "root": None,
                            "root_pid": None,
                            "candidate_pids": {"node:intent:p1:proposal": [7]},
                            "unresolved": False,
                        },
                    },
                }
            ],
        }
    ]
    ref = {"/tmp/dual-1.log.responsibility.db": {"requester_pid": 7}}
    agg = evaluate(reports, ref)
    usp = agg["untyped_shortest_path"]
    assert usp["unique_declared"] == 1
    assert usp["candidate_ok"] == 1.0
    assert usp["false_unique"] == 0
    assert usp["fuar"] == 0.0

    # wrong pid -> false unique
    reports[0]["anchors"][0]["baselines"]["untyped_shortest_path"]["root_pid"] = 8
    reports[0]["anchors"][0]["baselines"]["untyped_shortest_path"]["candidate_pids"] = {
        "node:intent:p1:proposal": [8]
    }
    agg = evaluate(reports, ref)
    assert agg["untyped_shortest_path"]["false_unique"] == 1
    assert agg["untyped_shortest_path"]["fuar"] == 1.0