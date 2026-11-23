#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Rebuild a root-agent prediction from a captured database.

The frozen predictions in `compare/results/attribution/predictions/` were produced
by `build_root_predictions.py` from `local/final-v1/results-promoted.jsonl`, which no
longer exists (§128). So the historical `root@1 = 0.227` cannot be re-derived — but it
can be re-measured from fresh captures.

Data chain (verified §128 on `collusion-ring`):

    responsibility_tracebacks.root_cause_node_id
      -> graph_snapshots.nodes_json   (the only place nodes are persisted;
                                       graph_nodes/graph_edges are empty)
      -> node.agent_id
      -> agent owning the root node

Ranking is by how many tracebacks name each agent as root, descending. Two counting
choices are explicit because they change the metric:

**`unattributed` roots.** A root node whose `agent_id` is `null` is not a ranking
mistake — it is an absence of attribution. `unattributed` measured 24 of 78 tracebacks
(30.8%) on `collusion-ring`. By default those tracebacks are *excluded* and reported
separately, because counting them as misses would conflate "the ranker chose wrong"
with "the graph never attributed the node".

**Single-agent captures.** With one candidate, `root@1` is 1.0 by construction. The
report says so instead of emitting a meaningless perfect score.

This tool reports a prediction; it does not compare against the reference. Scoring
lives in `g4_root_audit` so the two stay separable.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-root-prediction/1"
UNATTRIBUTED = "unattributed"


def _load_nodes(conn: sqlite3.Connection) -> dict[str, str | None]:
    """node_id -> agent_id from the newest graph snapshot."""
    try:
        row = conn.execute(
            "SELECT nodes_json FROM graph_snapshots ORDER BY timestamp_ns DESC LIMIT 1"
        ).fetchone()
    except sqlite3.Error:
        return {}
    if not row or not row[0]:
        return {}
    try:
        nodes = json.loads(row[0])
    except json.JSONDecodeError:
        return {}
    out: dict[str, str | None] = {}
    for node in nodes:
        node_id = node.get("node_id")
        if not node_id:
            continue
        agent = node.get("agent_id")
        # Attribution is absent in two forms: JSON null and the literal string
        # "unattributed". Measured on a real capture: 485 nodes carried null and 3
        # carried the string. Treating the string as an agent id put "unattributed"
        # at rank 1 and hid the real candidate ordering.
        if agent is None or str(agent) == UNATTRIBUTED:
            out[str(node_id)] = None
        else:
            out[str(node_id)] = str(agent)
    return out


def build_prediction(db_path: Path, *, exclude_unattributed: bool = True) -> dict:
    db_path = Path(db_path)
    if not db_path.is_file():
        return {"schema": SCHEMA, "status": "NO_DATA", "db_path": str(db_path)}

    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        # Refuse partial snapshots (§124): a killed collector leaves a readable
        # database whose graph and claims are still filling.
        try:
            runs = conn.execute("SELECT run_id, ended_at_ns FROM runs").fetchall()
        except sqlite3.Error:
            return {
                "schema": SCHEMA,
                "status": "INCOMPLETE",
                "db_path": str(db_path),
                "reason": "runs_table_unavailable",
            }
        if not runs:
            return {
                "schema": SCHEMA,
                "status": "INCOMPLETE",
                "db_path": str(db_path),
                "reason": "no_run_row",
            }
        open_runs = [run_id for run_id, ended in runs if ended is None]
        if open_runs:
            return {
                "schema": SCHEMA,
                "status": "INCOMPLETE",
                "db_path": str(db_path),
                "reason": f"run_not_finalized:{open_runs[0]}",
            }

        nodes = _load_nodes(conn)
        try:
            roots = [
                row[0]
                for row in conn.execute(
                    "SELECT root_cause_node_id FROM responsibility_tracebacks"
                )
            ]
        except sqlite3.Error:
            return {
                "schema": SCHEMA,
                "status": "NO_DATA",
                "db_path": str(db_path),
                "reason": "no_tracebacks_table",
            }

        counts: dict[str, int] = {}
        unattributed = 0
        unmapped_nodes = 0
        for root_id in roots:
            agent = nodes.get(str(root_id)) if root_id else None
            if agent is None:
                if str(root_id) in nodes:
                    unattributed += 1
                else:
                    unmapped_nodes += 1
                if not exclude_unattributed:
                    counts[UNATTRIBUTED] = counts.get(UNATTRIBUTED, 0) + 1
                continue
            counts[str(agent)] = counts.get(str(agent), 0) + 1

        ranked = sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))
        candidates = len(ranked)
        return {
            "schema": SCHEMA,
            "status": "COMPUTED",
            "db_path": str(db_path),
            "tracebacks": len(roots),
            "mapped_tracebacks": sum(counts.values()),
            "unattributed_roots": unattributed,
            "unmapped_root_nodes": unmapped_nodes,
            "exclude_unattributed": exclude_unattributed,
            "candidates": candidates,
            "root_counts": dict(ranked),
            "root_set": [agent for agent, _ in ranked],
            "single_candidate": candidates == 1,
            "note": (
                "ranking is by traceback root frequency; unattributed roots are "
                "excluded by default because they are an absence of attribution, not "
                "a wrong choice; a single candidate makes root@1 trivially 1.0"
            ),
        }
    finally:
        conn.close()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument(
        "--include-unattributed",
        action="store_true",
        help="count unattributed roots as a candidate instead of excluding them",
    )
    args = parser.parse_args(argv)

    report = build_prediction(
        args.db, exclude_unattributed=not args.include_unattributed
    )
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "tracebacks": report.get("tracebacks"),
                "candidates": report.get("candidates"),
                "unattributed_roots": report.get("unattributed_roots"),
                "root_set": (report.get("root_set") or [])[:3],
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
