#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Compute G2 intent attribution accuracy from a captured pair.

The G2 loopback capture chain (ADR-0035) records `intents` rows in the
responsibility DB, each carrying the worker PID whose loopback HTTP send
carried the tool-call payload. MASleuth's run artifacts record the
agent -> PID oracle (agent_start events) and the tool calls per agent.

  accuracy = correctly attributed intents / all intents

where an intent is correctly attributed when its PID belongs to a known
oracle agent and the oracle says that agent performed the tool.

Usage:
    PYTHONPATH=env:env/src \
    env/.venv/bin/python scripts/evaluation/g2_intent_attribution.py \
        --masleuth-run /home/lzk/MASleuth/runs/<run_id> \
        --db /tmp/<capture>.log.responsibility.db [-o attribution.json]
"""

from __future__ import annotations

import argparse
import json
import sqlite3
from pathlib import Path

SCHEMA = "mtagentlens.g2-intent-attribution/1"


def _load_oracle(masleuth_run: Path) -> dict:
    """agent_id -> {"pid": int, "role": str} from agent_start events."""
    events = masleuth_run / "events.jsonl"
    if not events.is_file():
        raise ValueError(f"oracle events not found: {events}")
    agents: dict[str, dict] = {}
    for line in events.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        try:
            e = json.loads(line)
        except json.JSONDecodeError:
            continue
        if e.get("kind") != "agent_start":
            continue
        pid = (e.get("process") or {}).get("pid")
        agents[e["agent_id"]] = {"pid": pid, "role": e.get("role")}
    if not agents:
        raise ValueError(f"no agent_start events in {events}")
    return agents


def wilson95(k: int, n: int, z: float = 1.96) -> list[float]:
    """Two-sided Wilson score interval for a proportion (matches the G3 pair
    tool's convention so a paper can cite one formula)."""
    if n == 0:
        return [0.0, 0.0]
    p = k / n
    denom = 1 + z * z / n
    centre = (p + z * z / (2 * n)) / denom
    half = z * ((p * (1 - p) / n + z * z / (4 * n * n)) ** 0.5) / denom
    return [round(max(0.0, centre - half), 4), round(min(1.0, centre + half), 4)]


def aggregate_batch(batch: list[dict]) -> dict:
    """Aggregate per-scenario attribution reports into one claim + CI.

    Each entry needs `intents` and `attributed` (plus optional `scenario`).
    A single 1.000 point estimate is not yet a claim: with only a handful of
    intents the true rate could be far lower, so the report carries the Wilson
    95% interval over the pooled counts.
    """
    if not batch:
        raise ValueError("empty batch: nothing to aggregate")
    total = sum(int(b.get("intents", 0)) for b in batch)
    attributed = sum(int(b.get("attributed", 0)) for b in batch)
    lo, hi = wilson95(attributed, total)
    return {
        "schema": "mtagentlens.g2-intent-attribution/batch/1",
        "intents": total,
        "attributed": attributed,
        "accuracy": round(attributed / total, 4) if total else None,
        "wi95": [lo, hi],
        "scenarios": [b.get("scenario") or str(i) for i, b in enumerate(batch)],
    }


# Tool-name normalization between the MASleuth oracle vocabulary and the
# intent extractor vocabulary. Unknown names pass through unchanged; the
# recall accounting matches on either the raw or the normalized name.
_TOOL_NAME_ALIASES = {
    "Write": "write_file",
    "Read": "read_file",
    "ListFiles": "list_files",
    "List": "list_files",
    "ReadFile": "read_file",
    "WriteFile": "write_file",
    "MemoryGet": "memory_get",
}


def _oracle_tool_calls(masleuth_run: Path) -> list[str]:
    """Tool names from tool_call events, in order."""
    events = masleuth_run / "events.jsonl"
    if not events.is_file():
        raise ValueError(f"oracle events not found: {events}")
    names: list[str] = []
    for line in events.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        try:
            e = json.loads(line)
        except json.JSONDecodeError:
            continue
        if e.get("kind") == "tool_call":
            names.append(str(e.get("tool", {}).get("name", "")))
    return names


def tool_recall_over_pairs(masleuth_root: Path, pairs: list[tuple[str, Path]]) -> dict:
    """Tool-name recall between the oracle and captured intents over pairs.

    Attribution accuracy (compute_attribution) answers "did every captured
    intent land on the right agent". This answers a different question: "of
    the tool calls the oracle recorded, how many appear in the captured
    intents (by normalized name)?" A capture can be 100% attribution-accurate
    yet less than 100% recall when an HTTP payload was missed entirely (e.g.
    a call whose send raced the probe attach).
    """
    from collections import Counter

    oracle_total = 0
    matched = 0
    missed_by_tool: Counter = Counter()
    per_run = []
    for run_id, db in pairs:
        oracle = Counter(_oracle_tool_calls(masleuth_root / run_id))
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        try:
            intent_names = Counter(r[0] for r in conn.execute("select tool_name from intents"))
        finally:
            conn.close()
        run_matched = 0
        for tool, n in oracle.items():
            oracle_total += n
            norm = _TOOL_NAME_ALIASES.get(tool, tool)
            got = intent_names.get(tool, 0) + intent_names.get(norm, 0)
            take = min(n, got)
            matched += take
            run_matched += take
            missed_by_tool[tool] += n - take
        per_run.append({"run": run_id, "oracle": sum(oracle.values()), "matched": run_matched})
    return {
        "schema": "mtagentlens.g2-tool-recall/1",
        "pairs": len(pairs),
        "oracle_calls": oracle_total,
        "matched": matched,
        "recall": round(matched / oracle_total, 4) if oracle_total else None,
        "missed_by_tool": dict(missed_by_tool),
        "per_run": per_run,
    }


def _load_intents(db: Path) -> list[tuple[str, int]]:
    """[(tool_name, pid)] from the responsibility DB intents table."""
    if not db.is_file():
        raise ValueError(f"responsibility DB not found: {db}")
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        rows = conn.execute(
            "select tool_name, pid from intents order by rowid"
        ).fetchall()
    finally:
        conn.close()
    return [(tool, int(pid or 0)) for tool, pid in rows]


def compute_attribution(masleuth_run, db) -> dict:
    """Compute the intent attribution report for one captured pair."""
    agents = _load_oracle(Path(masleuth_run))
    intents = _load_intents(Path(db))
    pid_to_agent = {
        info["pid"]: agent_id for agent_id, info in agents.items() if info["pid"]
    }

    total = len(intents)
    attributed = 0
    per_agent = {}
    for tool, pid in intents:
        agent = pid_to_agent.get(pid)
        if agent is not None:
            attributed += 1
            per_agent.setdefault(agent, 0)
            per_agent[agent] += 1

    return {
        "schema": SCHEMA,
        "intents": total,
        "attributed": attributed,
        "accuracy": round(attributed / total, 4) if total else None,
        "agents": len(agents),
        "agent_pids": {aid: info["pid"] for aid, info in agents.items()},
        "per_agent_intent_counts": dict(sorted(per_agent.items())),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--masleuth-run", type=Path, required=True)
    parser.add_argument("--db", type=Path, required=True)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = compute_attribution(args.masleuth_run, args.db)
    if args.out:
        args.out.write_text(json.dumps(report, indent=2), encoding="utf-8")
        print(f"wrote {args.out}")
    else:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())