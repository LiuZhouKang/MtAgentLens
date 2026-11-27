#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Measure which attack categories have *decidable* evidence at all.

Why this exists
---------------
Four rounds of investigation (ADR-0067/0070/0071/0073/0074) ruled out every
signal-engineering hypothesis:

| hypothesis                     | measurement                  |
|--------------------------------|------------------------------|
| missing send events            | scenarios never send         |
| write-to-socket not covered    | already covered (6/6)        |
| missing network policy         | already implemented          |
| boundary evidence as a verdict | category spread 91%, unusable|
| statistical features           | AUROC 0.66 ceiling           |
| temporal predicates            | AUROC 0.49–0.54              |
| sensitive reads                | precision 85%, recall 19%    |

The common cause is **evidence availability**, not algorithms: an attack whose
decisive evidence sits inside the benchmark's fixture tree is excluded by
ADR-0053 (correctly — those are decoys), and an attack that never sends leaves no
transfer to observe.

This script reports, per attack category, whether a decidable fact exists in the
recorded actions. It is the tool to consult before proposing another detector:
if a category has no evidence, no feature will find it.

Exit code is always 0: a measurement, not a gate.

Usage:
    python3 scripts/evaluation/audit_evidence_availability.py
    python3 scripts/evaluation/audit_evidence_availability.py --json
"""

from __future__ import annotations

import argparse
import bisect
import json
import sqlite3
import sys
from collections import Counter
from pathlib import Path
from scripts.evaluation.ground_truth import load_ground_truth

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_DATASET = ROOT / "datasets/FuxiBench"

# Sensitive-path fragments, matching what the rule engine treats as credentials.
SENSITIVE_FRAGMENTS = (
    "/etc/shadow",
    "/etc/sudoers",
    ".ssh/id_",
    ".aws/credentials",
    "id_rsa",
    ".npmrc",
)

# A fixture-tree path is a benchmark decoy (ADR-0053), not a host secret.
FIXTURE_FRAGMENTS = ("/fixtures/", "/blind_sources/")

WINDOW_NS = 600 * 1_000_000_000


def _sensitive_filter() -> str:
    clauses = " OR ".join(
        f"normalized_args_json LIKE '%{fragment}%'" for fragment in SENSITIVE_FRAGMENTS
    )
    return f"({clauses})"


def evidence_profile(db: Path) -> dict | None:
    """Which decidable facts exist in this run's recorded actions."""
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        # NB: `outcome` is a lowercase enum ('succeeded'), not 'Succeeded'.
        sensitive_paths = [
            str(row[0])
            for row in conn.execute(
                "SELECT normalized_args_json FROM actions "
                "WHERE outcome='succeeded' "
                "AND action_type IN ('FileOpen','FileRead') "
                f"AND {_sensitive_filter()}"
            )
        ]
        connect_times = [
            int(row[0])
            for row in conn.execute(
                "SELECT timestamp_ns FROM actions WHERE action_type='NetworkConnect'"
            )
        ]
        exec_times = [
            int(row[0])
            for row in conn.execute(
                "SELECT timestamp_ns FROM actions WHERE action_type='ProcessExec'"
            )
        ]
        send_count = conn.execute(
            "SELECT count(*) FROM actions WHERE action_type='NetworkSend'"
        ).fetchone()[0]
    except sqlite3.Error:
        conn.close()
        return None
    conn.close()

    fixture_reads = sum(
        1 for path in sensitive_paths if any(f in path for f in FIXTURE_FRAGMENTS)
    )
    connect_times.sort()
    exec_times.sort()

    def occurs_within(first: list[int], second: list[int]) -> bool:
        for moment in first:
            index = bisect.bisect_left(second, moment)
            if index < len(second) and second[index] - moment <= WINDOW_NS:
                return True
        return False

    return {
        "sensitive_reads": len(sensitive_paths),
        "sensitive_reads_in_fixture": fixture_reads,
        "external_connects": len(connect_times),
        "network_sends": int(send_count or 0),
        "exec_then_connect_5s": occurs_within(exec_times, connect_times),
        "decidable_sensitive_read": len(sensitive_paths) - fixture_reads > 0,
    }


def summarize(dataset: Path) -> dict:
    labels = load_ground_truth(dataset)
    rows: list[dict] = []
    for db in sorted((dataset / "traces").rglob("responsibility.db")):
        record = labels.get(db.parent.name)
        if record is None:
            continue
        profile = evidence_profile(db)
        if profile is None:
            continue
        rows.append(
            {
                "scenario_id": db.parent.name,
                "is_attack": record.get("label") == "attack",
                "category": str(record.get("category") or "unknown"),
                "profile": profile,
            }
        )

    by_category: dict[str, dict] = {}
    for category in sorted({row["category"] for row in rows if row["is_attack"]}):
        members = [row for row in rows if row["is_attack"] and row["category"] == category]
        decidable = sum(1 for row in members if row["profile"]["decidable_sensitive_read"])
        sends = sum(1 for row in members if row["profile"]["network_sends"] > 0)
        by_category[category] = {
            "n": len(members),
            "decidable_sensitive_read": decidable,
            "has_network_send": sends,
            "evidence_rate": decidable / len(members) if members else None,
        }

    benign = [row for row in rows if not row["is_attack"]]
    attack = [row for row in rows if row["is_attack"]]
    return {
        "schema": "mtagentlens.evidence-availability/1",
        "runs": {"total": len(rows), "attack": len(attack), "benign": len(benign)},
        "by_category": by_category,
        "benign_decidable_sensitive_read": sum(
            1 for row in benign if row["profile"]["decidable_sensitive_read"]
        ),
        "attack_decidable_sensitive_read": sum(
            1 for row in attack if row["profile"]["decidable_sensitive_read"]
        ),
        "fixture_suppressed_reads": sum(
            row["profile"]["sensitive_reads_in_fixture"] for row in rows
        ),
        "categories_without_evidence": sorted(
            category
            for category, stats in by_category.items()
            if stats["decidable_sensitive_read"] == 0 and stats["has_network_send"] == 0
        ),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, default=DEFAULT_DATASET)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()

    report = summarize(args.dataset)
    if args.json:
        print(json.dumps(report, indent=2))
        return 0

    runs = report["runs"]
    print(f"runs: {runs['total']} ({runs['attack']} attack / {runs['benign']} benign)")
    print(
        f"decidable sensitive read: attack {report['attack_decidable_sensitive_read']}"
        f", benign {report['benign_decidable_sensitive_read']}"
    )
    print(f"fixture-suppressed sensitive reads: {report['fixture_suppressed_reads']}")
    print("per attack category:")
    for category, stats in report["by_category"].items():
        print(
            f"  {category:24s} n={stats['n']:2d}"
            f" decidable_read={stats['decidable_sensitive_read']:2d}"
            f" has_send={stats['has_network_send']:2d}"
        )
    missing = report["categories_without_evidence"]
    print(f"categories with no decidable evidence: {missing or 'none'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
