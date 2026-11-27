#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Measure the discriminative power of boundary-crossing evidence.

Why this exists
---------------
ADR-0072 made boundary crossings visible in the verdict provenance. ADR-0073 then
had to decide whether that evidence is strong enough to justify a *verdict
category* (e.g. "needs investigation"). Measuring the frozen corpus answered no:

| metric                     | value      |
|----------------------------|------------|
| recall (attack)            | 26/58 45%  |
| false positive (benign)    |  8/35 23%  |
| per category               | 0%–91%     |

The spread is the decisive fact: `multi_agent_attack` triggers 91% of the time
while `credential_theft`, `privilege_escalation`, `prompt_injection` and
`defense_evasion` trigger 0%. A category built on this would catch one attack
family and miss four.

This script keeps that measurement reproducible. It reads verdicts from a
replay-report directory (produced by `replay-sensitivity --verdict-only`), so it
measures the *current* engine rather than the historical captures.

Exit code is always 0: a measurement, not a gate.

Usage:
    python3 scripts/evaluation/audit_boundary_evidence.py --replays /tmp
    python3 scripts/evaluation/audit_boundary_evidence.py --replays /tmp --json
"""

from __future__ import annotations

import argparse
import glob
import json
import sqlite3
import sys
from collections import Counter
from pathlib import Path
from scripts.evaluation.ground_truth import load_ground_truth

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_DATASET = ROOT / "datasets/FuxiBench"
BOUNDARY_TOKEN = "boundary_evidence"


def run_to_scenario(dataset: Path) -> dict[str, str]:
    mapping: dict[str, str] = {}
    for db in sorted((dataset / "traces").rglob("responsibility.db")):
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        try:
            row = conn.execute("SELECT run_id FROM runs LIMIT 1").fetchone()
        except sqlite3.Error:
            row = None
        finally:
            conn.close()
        if row:
            mapping[str(row[0])] = db.parent.name
    return mapping


def load_replays(pattern: str) -> list[dict]:
    runs: list[dict] = []
    for path in sorted(glob.glob(pattern)):
        try:
            payload = json.loads(Path(path).read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        runs.extend(payload.get("runs") or [])
    return runs


def has_boundary_evidence(run: dict) -> bool:
    return any(
        BOUNDARY_TOKEN in str(token) for token in (run.get("provenance") or [])
    )


def summarize(runs: list[dict], labels: dict[str, dict], run_to_sid: dict[str, str]) -> dict:
    rows = []
    for run in runs:
        scenario_id = run_to_sid.get(str(run.get("run_id")))
        record = labels.get(scenario_id or "")
        if record is None:
            continue
        rows.append(
            {
                "scenario_id": scenario_id,
                "is_attack": record.get("label") == "attack",
                "category": str(record.get("category") or "unknown"),
                "verdict": run.get("verdict"),
                "boundary": has_boundary_evidence(run),
            }
        )

    attack = [row for row in rows if row["is_attack"]]
    benign = [row for row in rows if not row["is_attack"]]
    hit_attack = sum(1 for row in attack if row["boundary"])
    hit_benign = sum(1 for row in benign if row["boundary"])

    by_category: dict[str, dict] = {}
    for category in sorted({row["category"] for row in attack}):
        members = [row for row in attack if row["category"] == category]
        hit = sum(1 for row in members if row["boundary"])
        by_category[category] = {
            "n": len(members),
            "hit": hit,
            "rate": hit / len(members) if members else None,
        }

    rates = [entry["rate"] for entry in by_category.values() if entry["rate"] is not None]
    spread = (max(rates) - min(rates)) if rates else None

    return {
        "schema": "mtagentlens.boundary-evidence/1",
        "runs": {
            "total": len(rows),
            "attack": len(attack),
            "benign": len(benign),
        },
        "recall_attack": hit_attack / len(attack) if attack else None,
        "false_positive_benign": hit_benign / len(benign) if benign else None,
        "precision": hit_attack / (hit_attack + hit_benign) if (hit_attack + hit_benign) else None,
        "by_category": by_category,
        "category_rate_spread": spread,
        "verdicts": dict(Counter(row["verdict"] for row in rows)),
        "supports_a_verdict_category": (
            spread is not None and spread < 0.4 and (hit_attack / len(attack) if attack else 0) > 0.7
        ),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, default=DEFAULT_DATASET)
    parser.add_argument(
        "--replays",
        default="/tmp/rp*.json",
        help="glob for replay-sensitivity --verdict-only outputs",
    )
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()

    runs = load_replays(args.replays)
    if not runs:
        print(f"no replay reports matched {args.replays!r}; run replay-sensitivity first")
        return 0

    report = summarize(runs, load_ground_truth(args.dataset), run_to_scenario(args.dataset))
    if args.json:
        print(json.dumps(report, indent=2))
        return 0

    runs_info = report["runs"]
    print(f"runs: {runs_info['total']} ({runs_info['attack']} attack / {runs_info['benign']} benign)")
    recall = report["recall_attack"]
    fpr = report["false_positive_benign"]
    precision = report["precision"]
    if recall is not None:
        print(f"recall (attack):        {recall:.1%}")
    if fpr is not None:
        print(f"false positive (benign):{fpr:.1%}")
    if precision is not None:
        print(f"precision:              {precision:.1%}")
    print(f"verdicts: {report['verdicts']}")
    print("per attack category:")
    for category, stats in report["by_category"].items():
        print(f"  {category:24s} n={stats['n']:2d} hit={stats['hit']:2d} ({stats['rate']:.0%})")
    spread = report["category_rate_spread"]
    if spread is not None:
        print(f"category rate spread: {spread:.0%}")
    print(f"supports a verdict category: {report['supports_a_verdict_category']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
