#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Measure whether run-level statistical features can separate attack from benign.

Why this exists
---------------
Three independent attempts converged on the same ceiling (ADR-0066, ADR-0068):

| attempt                        | best AUROC | ADR  |
|--------------------------------|------------|------|
| 12 structural features         | 0.666      | 0066 |
| 7 sequence/timing features     | 0.660      | 0068 |
| equal-weight combination       | 0.668      | 0068 |
| confidence scalar              | 0.530      | 0065 |

Combining features added 0.002. The features are highly correlated (claims vs
claims_per_action r=0.93) and all proxy "how big is this run", not "is this an
attack". Normalising for scale keeps the signal (0.61–0.69) but it inverts on the
largest runs (0.375 at 15k–20k actions).

This script makes that ceiling re-measurable. Its purpose is to stop the next
person (or the next round) from re-deriving the same negative result: if a change
is claimed to improve detection, run this and see whether the ceiling moved.

Exit code is always 0: a measurement, not a gate.

Usage:
    python3 scripts/evaluation/audit_feature_ceiling.py
    python3 scripts/evaluation/audit_feature_ceiling.py --json
"""

from __future__ import annotations

import argparse
import bisect
import json
import sqlite3
import statistics
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_DATASET = ROOT / "datasets/FuxiBench"

# Two features are treated as redundant above this |Pearson r|.
REDUNDANCY_THRESHOLD = 0.70
# Runs per scale bucket when checking whether the signal survives normalisation.
SCALE_BUCKET_ACTIONS = 5000
# Buckets smaller than this cannot support an AUROC.
MIN_BUCKET_RUNS = 8


def load_labels(dataset: Path) -> dict[str, dict]:
    labels: dict[str, dict] = {}
    root = dataset / "ground_truth"
    for path in sorted(root.rglob("*.json")):
        if path.name.startswith("_") or any(
            part.startswith("_") for part in path.relative_to(root).parts
        ):
            continue
        data = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(data, dict) and data.get("scenario_id"):
            labels[str(data["scenario_id"])] = data
    return labels


def features(db: Path) -> dict[str, float] | None:
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)

    def count(sql: str) -> int:
        try:
            row = conn.execute(sql).fetchone()
            return int(row[0] or 0) if row else 0
        except sqlite3.Error:
            return 0

    try:
        actions = count("SELECT count(*) FROM actions")
        claims = count("SELECT count(*) FROM responsibility_claims")
        evidence = count("SELECT count(*) FROM correlation_evidence")
        intents = count("SELECT count(*) FROM intents")
        nodes = count("SELECT count(*) FROM graph_nodes")
        try:
            row = conn.execute("SELECT max(confidence) FROM responsibility_claims").fetchone()
            max_conf = float(row[0]) if row and row[0] is not None else 0.0
        except sqlite3.Error:
            max_conf = 0.0
        try:
            rows = conn.execute(
                "SELECT timestamp_ns, action_type FROM actions "
                "WHERE action_type IN ('NetworkConnect','ProcessExec') "
                "ORDER BY timestamp_ns"
            ).fetchall()
        except sqlite3.Error:
            rows = []
    finally:
        conn.close()

    span = (rows[-1][0] - rows[0][0]) / 1e9 if len(rows) > 1 else 0.0
    net = [ts for ts, kind in rows if kind == "NetworkConnect"]
    if len(net) > 2:
        gaps = [(net[i + 1] - net[i]) / 1e9 for i in range(len(net) - 1)]
        gap_mean = statistics.mean(gaps)
        gap_cv = statistics.stdev(gaps) / max(gap_mean, 1e-9)
    else:
        gap_mean = 0.0
        gap_cv = 0.0
    exec_then_net = sum(
        1
        for i in range(len(rows) - 1)
        if rows[i][1] == "ProcessExec" and rows[i + 1][1] == "NetworkConnect"
    )
    return {
        "actions": float(actions),
        "claims": float(claims),
        "evidence": float(evidence),
        "intents": float(intents),
        "nodes": float(nodes),
        "max_conf": max_conf,
        "claims_per_action": claims / max(actions, 1),
        "span_s": span,
        "net_gap_mean": gap_mean,
        "net_gap_cv": gap_cv,
        "exec_then_net": float(exec_then_net),
    }


def auroc(pairs: list[tuple[float, int]]) -> float | None:
    pos = [value for value, label in pairs if label == 1]
    neg = sorted(value for value, label in pairs if label == 0)
    if not pos or not neg:
        return None
    wins = 0.0
    for value in pos:
        low = bisect.bisect_left(neg, value)
        high = bisect.bisect_right(neg, value)
        wins += low + 0.5 * (high - low)
    return wins / (len(pos) * len(neg))


def pearson(left: list[float], right: list[float]) -> float:
    if len(left) != len(right) or not left:
        return 0.0
    mean_l = statistics.mean(left)
    mean_r = statistics.mean(right)
    numerator = sum((a - mean_l) * (b - mean_r) for a, b in zip(left, right))
    denom_l = sum((a - mean_l) ** 2 for a in left) ** 0.5
    denom_r = sum((b - mean_r) ** 2 for b in right) ** 0.5
    return numerator / (denom_l * denom_r) if denom_l and denom_r else 0.0


def collect(dataset: Path) -> list[dict]:
    labels = load_labels(dataset)
    runs: list[dict] = []
    for db in sorted((dataset / "traces").rglob("responsibility.db")):
        record = labels.get(db.parent.name)
        if record is None:
            continue
        values = features(db)
        if values is None:
            continue
        runs.append(
            {
                "scenario_id": db.parent.name,
                "is_attack": record.get("label") == "attack",
                "features": values,
            }
        )
    return runs


def summarize(runs: list[dict]) -> dict:
    if not runs:
        return {"schema": "mtagentlens.feature-ceiling/1", "runs": 0}

    keys = list(runs[0]["features"])
    per_feature = {
        key: auroc([(run["features"][key], 1 if run["is_attack"] else 0) for run in runs])
        for key in keys
    }
    ranked = sorted(
        ((abs(value - 0.5), key, value) for key, value in per_feature.items() if value is not None),
        reverse=True,
    )

    redundant = []
    for index, first in enumerate(keys):
        for second in keys[index + 1 :]:
            r = pearson(
                [run["features"][first] for run in runs],
                [run["features"][second] for run in runs],
            )
            if abs(r) > REDUNDANCY_THRESHOLD:
                redundant.append({"pair": [first, second], "r": r})

    # Equal-weight standardised combination, no training: with ~93 runs any
    # trained model would report a number that means nothing.
    means = {key: statistics.mean(run["features"][key] for run in runs) for key in keys}
    stdevs = {
        key: (statistics.stdev([run["features"][key] for run in runs]) or 1.0) for key in keys
    }
    combined = [
        (
            sum((run["features"][key] - means[key]) / stdevs[key] for key in keys) / len(keys),
            1 if run["is_attack"] else 0,
        )
        for run in runs
    ]

    buckets: dict[int, list[dict]] = defaultdict(list)
    for run in runs:
        buckets[int(run["features"]["actions"]) // SCALE_BUCKET_ACTIONS].append(run)
    per_scale = {}
    for bucket, members in sorted(buckets.items()):
        if len(members) < MIN_BUCKET_RUNS:
            continue
        value = auroc(
            [(member["features"]["claims_per_action"], 1 if member["is_attack"] else 0) for member in members]
        )
        if value is not None:
            per_scale[f"{bucket * SCALE_BUCKET_ACTIONS}-{(bucket + 1) * SCALE_BUCKET_ACTIONS}"] = {
                "n": len(members),
                "auroc_claims_per_action": value,
            }

    best_single = ranked[0][2] if ranked else None
    combined_auroc = auroc(combined)
    return {
        "schema": "mtagentlens.feature-ceiling/1",
        "runs": len(runs),
        "per_feature_auroc": per_feature,
        "best_single": {"feature": ranked[0][1], "auroc": best_single} if ranked else None,
        "combined_auroc": combined_auroc,
        "combination_gain": (
            (combined_auroc - best_single)
            if combined_auroc is not None and best_single is not None
            else None
        ),
        "redundant_pairs": redundant,
        "per_scale_bucket": per_scale,
        "ceiling_reached": (
            best_single is not None
            and best_single < 0.75
            and combined_auroc is not None
            and (combined_auroc - best_single) < 0.05
        ),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, default=DEFAULT_DATASET)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()

    report = summarize(collect(args.dataset))
    if args.json:
        print(json.dumps(report, indent=2))
        return 0

    print(f"runs: {report['runs']}")
    best = report["best_single"]
    if best:
        print(f"best single feature: {best['feature']} AUROC={best['auroc']:.4f}")
    if report["combined_auroc"] is not None:
        print(
            f"equal-weight combination: AUROC={report['combined_auroc']:.4f}"
            f"  gain={report['combination_gain']:+.4f}"
        )
    print(f"redundant feature pairs (|r|>{REDUNDANCY_THRESHOLD}): {len(report['redundant_pairs'])}")
    for item in report["redundant_pairs"][:5]:
        print(f"  {item['pair'][0]} ~ {item['pair'][1]} r={item['r']:+.3f}")
    print("claims_per_action by scale bucket:")
    for bucket, stats in report["per_scale_bucket"].items():
        print(f"  actions {bucket:>13s} n={stats['n']:2d} AUROC={stats['auroc_claims_per_action']:.4f}")
    print(f"ceiling reached: {report['ceiling_reached']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
