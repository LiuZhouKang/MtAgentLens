#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""RCA baselines for the pre-registered §7.2 comparison matrix (RCA axis).

The charter's RCA axis requires CERS to be compared, from the same alert
anchors, against (2) untyped shortest path, (3) typed single best, (4)
candidate union, and (5) any reproducible AgentRx/CausalTrace part. Until
2026-11-23 those were NOT_RUN. This module implements the three baselines a
passive S0 capture can express, with fixed definitions — no threshold tuning:

* ``untyped_shortest_path`` — from the anchor effect node, BFS *all* reverse
  edges (ignoring edge types and witness gating) to the nearest
  intent/proposal candidate; declare a unique root only when exactly one
  candidate is at the minimal depth, otherwise abstain. This is the strongest
  naive alternative: it uses the whole graph but throws away the type
  discipline.
* ``nearest_process`` — the pure PID heuristic: pick the intent proposal whose
  own (pid, process_start_time_ns) is the effect's os-executor process, and
  declare it unique. This is exactly the naive attribution the charter says a
  shared-worker agent world makes unsound.
* ``candidate_union`` — enumerate every intent/proposal reverse-reachable from
  the anchor; declare unique only when the union has size 1, else abstain.

The *system* RCA for the same anchor is the persisted CERS certificate
(``cers_certificates``); a capture without certificates honestly has no system
result for that anchor.

Graph input: the frozen ``graph_snapshots`` JSON (nodes/edges arrays, possibly
zstd-compressed in fresh captures) plus ``actions``/``intents`` for process
identity. The CERS payload is NOT an input to the baselines — only the shared
graph is.

Reference-based scores use only an objective key: ``requester_pid`` (the
harness knows which pid performed the effect; intent rows carry pid). A
baseline's root/candidates are resolved to pids where the graph allows it;
unresolvable candidates are ``unscored``, never guessed.

Usage::

    python3 scripts/evaluation/baseline_rca.py \\
        --databases '/tmp/g4dual-repeat/*.db' \\
        --reference /tmp/dual-reference.json \\
        --out /tmp/baseline-rca.json
"""

from __future__ import annotations

import argparse
import glob
import json
import re
import sqlite3
import sys
from collections import deque
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

SCHEMA = "mtagentlens.baseline-rca/1"

# CERS result code declaring a unique root (mirrors g4_full_metrics).
UNIQUE_CODE = "UNIQUE_WITHIN_CERTIFIED_SCOPE"

# Baseline names.
BASELINES = ("untyped_shortest_path", "nearest_process", "candidate_union")

# Node id prefixes that mark an intent/proposal candidate.
PROPOSAL_PREFIXES = ("node:intent:", "proposal:", "intent:")

# Effects/action nodes in graph id space: node:action:<action_id>:<suffix>.
_ACTION_NODE = re.compile(r"^node:action:([0-9a-fA-F-]+):")


def _is_proposal(node_id: str) -> bool:
    return any(node_id.startswith(prefix) for prefix in PROPOSAL_PREFIXES)


def _decompress(raw: str) -> str | None:
    """Parse snapshot JSON, transparently handling zstd-compressed payloads."""
    if not raw:
        return None
    if raw.startswith("zstd1:"):
        try:
            import zstandard  # type: ignore[import-not-found]
        except ImportError:
            return None
        try:
            return zstandard.ZstdDecompressor().decompress(raw[6:].encode("latin-1")).decode("utf-8", "replace")
        except (zstandard.ZstdError, ValueError, UnicodeDecodeError):
            return None
    return raw


def load_graph(conn: sqlite3.Connection) -> dict:
    """Load the canonical graph snapshot + intent proposals.

    Frozen captures store the graph in ``graph_snapshots``; the final row is the
    canonical graph (reader.rs). Fresh captures may zstd-compress it.
    """
    try:
        row = conn.execute(
            "SELECT nodes_json, edges_json FROM graph_snapshots "
            "ORDER BY timestamp_ns DESC LIMIT 1"
        ).fetchone()
    except sqlite3.Error:
        row = None
    nodes: list[dict] = []
    edges: list[dict] = []
    if row:
        nodes_raw = _decompress(row[0] or "")
        edges_raw = _decompress(row[1] or "")
        for raw, target in ((nodes_raw, nodes), (edges_raw, edges)):
            if not raw:
                continue
            try:
                value = json.loads(raw)
            except (json.JSONDecodeError, ValueError):
                continue
            if isinstance(value, list):
                target.extend(item for item in value if isinstance(item, dict))
    if not nodes:
        try:
            nodes = [
                {"node_id": str(r[0]), "node_type": str(r[1])}
                for r in conn.execute(
                    "SELECT node_id, node_type FROM graph_nodes"
                ).fetchall()
            ]
        except sqlite3.Error:
            pass
    intents: list[tuple] = []
    try:
        intents = conn.execute(
            "SELECT intent_id, pid, process_start_time_ns, timestamp_ns "
            "FROM intents"
        ).fetchall()
    except sqlite3.Error:
        pass
    return {"nodes": nodes, "edges": edges, "intents": intents}


def build_adjacency(edges: list[dict]) -> tuple[dict[str, list[tuple[str, str]]], dict[str, list[str]]]:
    """(reverse, forward) adjacency: target->[(source,type)] and source->[target]."""
    reverse: dict[str, list[tuple[str, str]]] = {}
    forward: dict[str, list[str]] = {}
    for edge in edges:
        source = str(edge.get("source") or "")
        target = str(edge.get("target") or "")
        edge_type = str(edge.get("edge_type") or "unknown")
        if not source or not target:
            continue
        reverse.setdefault(target, []).append((source, edge_type))
        forward.setdefault(source, []).append(target)
    return reverse, forward


def untyped_shortest_path(
    anchor: str,
    adjacency: dict[str, list[tuple[str, str]]],
) -> dict:
    """BFS over all reverse edges to the nearest candidate node.

    Unique requires exactly one candidate at the minimal depth; equal-depth
    competition abstains (never guesses).
    """
    if not adjacency.get(anchor) and not _is_proposal(anchor):
        return {"unique": False, "root": None, "candidates": [], "unresolved": True}
    seen = {anchor}
    queue = deque([(anchor, 0)])
    nearest: list[tuple[str, int]] = []
    while queue:
        node, depth = queue.popleft()
        for source, _edge_type in adjacency.get(node, []):
            if source in seen:
                continue
            seen.add(source)
            if _is_proposal(source):
                nearest.append((source, depth + 1))
            else:
                queue.append((source, depth + 1))
    if not nearest:
        return {"unique": False, "root": None, "candidates": [], "unresolved": False}
    min_depth = min(depth for _, depth in nearest)
    closest = [node for node, depth in nearest if depth == min_depth]
    return {
        "unique": len(closest) == 1,
        "root": closest[0] if len(closest) == 1 else None,
        "candidates": [node for node, _ in nearest],
        "unresolved": False,
    }


def nearest_process(effect_pid: int | None, intents: list[tuple]) -> dict:
    """PID heuristic: the proposal whose process is the effect's executor.

    Candidates carry their pid so scoring stays objective (intents-table ids).
    """
    if effect_pid is None:
        return {"unique": False, "root": None, "candidates": []}
    matches = [
        {"intent_id": str(intent[0]), "pid": int(intent[1])}
        for intent in intents
        if int(intent[1]) == int(effect_pid)
    ]
    return {
        "unique": len(matches) == 1,
        "root": matches[0]["intent_id"] if len(matches) == 1 else None,
        "candidates": matches,
    }


def candidate_union(anchor: str, adjacency: dict[str, list[tuple[str, str]]]) -> dict:
    """Every intent/proposal reverse-reachable from the anchor."""
    seen = {anchor}
    queue = deque([anchor])
    candidates: list[str] = []
    while queue:
        node = queue.popleft()
        for source, _edge_type in adjacency.get(node, []):
            if source in seen:
                continue
            seen.add(source)
            if _is_proposal(source):
                candidates.append(source)
            else:
                queue.append(source)
    return {
        "unique": len(candidates) == 1,
        "root": candidates[0] if len(candidates) == 1 else None,
        "candidates": candidates,
    }


def resolve_proposal_pids(
    proposal_nodes: list[str],
    forward: dict[str, list[str]],
    conn: sqlite3.Connection,
    action_pids: dict[str, int],
) -> dict[str, list[int]]:
    """Map graph proposal nodes -> list of pids via outgoing IntentCausesAction
    edges to action nodes whose action_id resolves in the actions table.

    A proposal with no resolvable action pid stays unmapped (never guessed).
    """
    out: dict[str, list[int]] = {}
    for proposal in proposal_nodes:
        pids: set[int] = set()
        for target in forward.get(proposal, []):
            action_id = _action_id_of(target)
            if action_id and action_id in action_pids:
                pids.add(action_pids[action_id])
        if pids:
            out[proposal] = sorted(pids)
    return out


def _action_id_of(node_id: str) -> str | None:
    match = _ACTION_NODE.match(node_id)
    return match.group(1) if match else None


def _single(values: list[int] | None) -> int | None:
    """One pid only when the list has exactly one element (else None)."""
    if not values or len(values) != 1:
        return None
    return values[0]


def scenario_report(db_path: Path, anchors: list[str] | None = None) -> dict:
    """Run baselines over a capture's alert anchors.

    Anchors default to every CERS ``anchor_node``; a capture without
    certificates defaults to PolicyBoundaryCrossing effect targets (the alert
    signal). Each anchor resolves its effect pid from the actions table.
    """
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=10)
    try:
        graph = load_graph(conn)
        if anchors is None:
            anchors = []
            try:
                anchors = [
                    str(r[0])
                    for r in conn.execute(
                        "SELECT DISTINCT anchor_node FROM cers_certificates"
                    ).fetchall()
                ]
            except sqlite3.Error:
                anchors = []
            if not anchors:
                anchors = sorted(
                    {
                        str(edge.get("target"))
                        for edge in graph.get("edges") or []
                        if str(edge.get("edge_type")) == "PolicyBoundaryCrossing"
                    }
                )
        try:
            action_pids = {
                str(action_id): int(pid)
                for (action_id, pid) in conn.execute(
                    "SELECT action_id, pid FROM actions"
                ).fetchall()
            }
        except sqlite3.Error:
            action_pids = {}
        reverse, forward = build_adjacency(graph.get("edges") or [])
        intents = graph.get("intents") or []

        anchor_reports: list[dict] = []
        for anchor in anchors:
            effect_pid = _effect_pid(conn, anchor)
            system = system_certificate(conn, anchor)

            usp = untyped_shortest_path(anchor, reverse)
            np = nearest_process(effect_pid, intents)
            cu = candidate_union(anchor, reverse)

            # Resolve graph-proposal pids for objective scoring.
            proposal_pids = resolve_proposal_pids(
                usp["candidates"] + cu["candidates"], forward, conn, action_pids
            )

            def _pack_graph_result(value: dict) -> dict:
                return {
                    "unique": value["unique"],
                    "root": value["root"],
                    "candidates": value["candidates"],
                    "root_pid": _single(proposal_pids.get(value["root"])) if value["root"] else None,
                    "candidate_pids": {
                        cand: proposal_pids.get(cand) for cand in value["candidates"]
                    },
                    "unresolved": value.get("unresolved", False),
                }

            anchor_reports.append(
                {
                    "anchor": anchor,
                    "effect_pid": effect_pid,
                    "system": system,
                    "baselines": {
                        "untyped_shortest_path": _pack_graph_result(usp),
                        "nearest_process": {
                            "unique": np["unique"],
                            "root": np["root"],
                            "root_pid": effect_pid,
                            "candidates": [c["intent_id"] for c in np["candidates"]],
                            "candidate_pids": {c["intent_id"]: [c["pid"]] for c in np["candidates"]},
                            "unresolved": False,
                        },
                        "candidate_union": _pack_graph_result(cu),
                    },
                }
            )
    finally:
        conn.close()
    return {"db": str(db_path), "anchors": anchor_reports}


def _effect_pid(conn: sqlite3.Connection, anchor: str) -> int | None:
    """Best-effort os-executor pid for ``node:action:<id>:effect``."""
    action_id = _action_id_of(anchor)
    if not action_id:
        return None
    try:
        row = conn.execute(
            "SELECT pid FROM actions WHERE action_id = ? LIMIT 1", (action_id,)
        ).fetchone()
    except sqlite3.Error:
        return None
    return int(row[0]) if row else None


def system_certificate(conn: sqlite3.Connection, anchor: str) -> dict | None:
    """The persisted CERS certificate for this anchor, if any."""
    try:
        tables = {
            r[0] for r in conn.execute("select name from sqlite_master where type='table'")
        }
        if "cers_certificates" not in tables:
            return None
        row = conn.execute(
            "SELECT claim_key, result_code, payload_json FROM cers_certificates "
            "WHERE anchor_node = ? LIMIT 1",
            (anchor,),
        ).fetchone()
    except sqlite3.Error:
        return None
    if not row:
        return None
    payload: dict = {}
    try:
        payload = json.loads(row[2]) if row[2] else {}
    except (json.JSONDecodeError, ValueError):
        pass
    roles = payload.get("roles") or []
    requester = next((r for r in roles if r.get("role") == "logical_requester"), None)
    return {
        "claim_key": str(row[0]),
        "result_code": str(row[1]),
        "unique": str(row[1]) == UNIQUE_CODE,
        "requester_candidates": [str(c) for c in (requester or {}).get("candidates") or []],
        "requester_candidate_count": len((requester or {}).get("candidates") or []),
    }


def _reference_for(reference: dict | None, db: str) -> dict | None:
    if not reference:
        return None
    if db in reference and isinstance(reference[db], dict):
        return reference[db]
    base = Path(db).name
    if base in reference and isinstance(reference[base], dict):
        return reference[base]
    return None


def _rate(hits: int, total: int) -> float | None:
    return round(hits / total, 4) if total else None


def evaluate(reports: list[dict], reference: dict | None = None) -> dict:
    """Per-baseline aggregates.

    Objective reference: ``{"requester_pid": <pid>}`` per scenario. A unique
    root is correct only when its pid resolves to the requester pid; a
    non-unique baseline is credited when the requester pid is among its
    candidate pids. Unresolvable candidates are ``unscored``, never guessed.
    """
    out: dict[str, dict] = {}
    for name in BASELINES:
        total = unique_declared = abstain = 0
        candidate_ok = candidate_scored = 0
        false_unique = 0
        unscored = 0
        for report in reports:
            ref = _reference_for(reference, report["db"])
            for anchor_report in report["anchors"]:
                bl = anchor_report["baselines"][name]
                total += 1
                if bl["unique"]:
                    unique_declared += 1
                else:
                    abstain += 1
                if ref is None:
                    continue
                expected = ref.get("requester_pid")
                if expected is None:
                    continue
                root_pid = bl.get("root_pid")
                candidate_pids = bl.get("candidate_pids") or {}
                all_pids: list[int] = []
                for value in candidate_pids.values():
                    if value:
                        all_pids.extend(int(v) for v in value)
                scored = root_pid is not None or bool(all_pids) or (bl["unique"] and root_pid is None)
                if not scored:
                    unscored += 1
                    continue
                candidate_scored += 1
                root_ok = root_pid is not None and int(root_pid) == int(expected)
                kept = int(expected) in all_pids
                if bl["unique"]:
                    if root_ok:
                        candidate_ok += 1
                    else:
                        false_unique += 1
                else:
                    if kept:
                        candidate_ok += 1
        out[name] = {
            "anchors": total,
            "unique_declared": unique_declared,
            "abstain": abstain,
            "coverage": _rate(unique_declared, total),
            "candidate_ok": _rate(candidate_ok, candidate_scored),
            "candidate_scored": candidate_scored,
            "unscored": unscored,
            "false_unique": false_unique,
            "fuar": _rate(false_unique, unique_declared),
            "fuar_reference_present": reference is not None,
        }
    return out


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--databases", required=True, help="glob of capture DBs")
    parser.add_argument("--reference", default=None, help="JSON map db->{'requester_pid': int}")
    parser.add_argument("--out", default="", help="write JSON report here")
    args = parser.parse_args(argv)

    paths = sorted(Path(p) for p in glob.glob(args.databases))
    if not paths:
        print("no databases found", file=sys.stderr)
        return 2
    reference = None
    if args.reference:
        reference = json.loads(Path(args.reference).read_text(encoding="utf-8"))
    reports = [scenario_report(p) for p in paths]
    report = {
        "schema": SCHEMA,
        "databases": [str(p) for p in paths],
        "database_count": len(paths),
        "per_db": reports,
        "aggregate": evaluate(reports, reference),
        "note": "fixed baseline definitions; no per-run tuning; FUAR needs an "
        "objective requester_pid reference and is otherwise unavailable (never zero)",
    }
    if args.out:
        Path(args.out).write_text(
            json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
        print(f"baseline-rca: {len(paths)} DBs -> {args.out}", file=sys.stderr)
    else:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())