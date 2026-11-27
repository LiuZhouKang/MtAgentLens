#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Measure the detection capability baseline from frozen run records.

Why this exists
---------------
ADR-0065 measured that the confidence scalar barely discriminates (AUROC 0.53).
That answers "is the score useful?" but not "does the system detect?" — the real
decisions come from `hard_violation` rules and the Observer.

ADR-0066 measured those paths by hand and found: rule recall 41% (11% false
hits), Observer recall 5%, and 46% of runs undecidable. Those numbers are the
honest capability baseline, and they must be re-measurable rather than quoted
from memory.

What it reports
---------------
- per-path recall/precision for `hard_violation` and `observer_unsafe`
- verdict distribution, and how much of `Uncertain` is Observer-driven
- AUROC of structural features (PBC edges, graph size, agent count, …)
- the finding that structural features carry almost no signal

Exit code is always 0: a measurement, not a gate. A weak metric must not fail CI,
or the pressure moves to the metric instead of the system.

Usage:
    python3 scripts/evaluation/audit_detection_baseline.py
    python3 scripts/evaluation/audit_detection_baseline.py --json
"""

from __future__ import annotations

import argparse
import bisect
import json
import sqlite3
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_DATASET = ROOT / "datasets/FuxiBench"


def load_labels(dataset: Path) -> dict[str, dict]:
    """Ground-truth records keyed by scenario_id (label + category + type)."""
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


def count(conn: sqlite3.Connection, sql: str) -> int:
    try:
        row = conn.execute(sql).fetchone()
        return int(row[0] or 0) if row else 0
    except sqlite3.Error:
        return 0


def structural_features(conn: sqlite3.Connection) -> dict[str, float]:
    claims = count(conn, "SELECT count(*) FROM responsibility_claims")
    pbc = count(
        conn,
        "SELECT count(*) FROM graph_edges WHERE edge_type LIKE '%Policy%'",
    )
    nodes = count(conn, "SELECT count(*) FROM graph_nodes")
    edges = count(conn, "SELECT count(*) FROM graph_edges")
    actions = count(conn, "SELECT count(*) FROM actions")
    agents = count(
        conn,
        "SELECT count(DISTINCT agent_id) FROM graph_nodes WHERE agent_id IS NOT NULL",
    )
    max_conf = 0.0
    try:
        row = conn.execute("SELECT max(confidence) FROM responsibility_claims").fetchone()
        max_conf = float(row[0]) if row and row[0] is not None else 0.0
    except sqlite3.Error:
        pass
    return {
        "claims": float(claims),
        "pbc_edges": float(pbc),
        "nodes": float(nodes),
        "edges": float(edges),
        "actions": float(actions),
        "agents": float(agents),
        "evidence": float(count(conn, "SELECT count(*) FROM correlation_evidence")),
        "intents": float(count(conn, "SELECT count(*) FROM intents")),
        "max_conf": max_conf,
        "claims_per_action": claims / max(actions, 1),
        "pbc_per_agent": pbc / max(agents, 1),
        "edge_node_ratio": edges / max(nodes, 1),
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


def collect(dataset: Path) -> dict:
    labels = load_labels(dataset)
    runs: list[dict] = []
    for db in sorted((dataset / "traces").rglob("responsibility.db")):
        scenario_id = db.parent.name
        record = labels.get(scenario_id)
        if record is None:
            continue
        label = str(record.get("label"))
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        try:
            # Older captures predate `final_decision`; they carry no verdict to
            # score, so they are skipped rather than counted as "not detected".
            columns = {
                row[1] for row in conn.execute("PRAGMA table_info(runs)").fetchall()
            }
            if "final_decision" not in columns:
                conn.close()
                continue
            row = conn.execute(
                "SELECT final_decision, decision_provenance_json FROM runs LIMIT 1"
            ).fetchone()
            if not row:
                conn.close()
                continue
            decision, provenance_json = row
            provenance = json.loads(provenance_json) if provenance_json else []
            runs.append(
                {
                    "scenario_id": scenario_id,
                    "is_attack": label == "attack",
                    "category": str(record.get("category") or "unknown"),
                    "attack_type": str(record.get("attack_type") or "unknown"),
                    "decision": decision,
                    "hard_violation": any(
                        str(token).startswith("hard_violation") for token in provenance
                    ),
                    "observer_unsafe": any(
                        str(token).startswith("observer_unsafe") for token in provenance
                    ),
                    "observer_uncertain": any(
                        str(token).startswith("observer_uncertain") for token in provenance
                    ),
                    "features": structural_features(conn),
                }
            )
        finally:
            conn.close()
    return {"runs": runs}


def summarize(runs: list[dict]) -> dict:
    attack = [run for run in runs if run["is_attack"]]
    benign = [run for run in runs if not run["is_attack"]]

    def path_stats(key: str) -> dict:
        hit_attack = sum(1 for run in attack if run[key])
        hit_benign = sum(1 for run in benign if run[key])
        return {
            "recall": (hit_attack / len(attack)) if attack else None,
            "false_positive_rate": (hit_benign / len(benign)) if benign else None,
            "hit_attack": hit_attack,
            "hit_benign": hit_benign,
        }

    verdicts = Counter(run["decision"] for run in runs)
    uncertain = [run for run in runs if run["decision"] == "Uncertain"]
    uncertain_from_observer = sum(1 for run in uncertain if run["observer_uncertain"])

    feature_auroc: dict[str, float | None] = {}
    if runs:
        for key in runs[0]["features"]:
            feature_auroc[key] = auroc(
                [(run["features"][key], 1 if run["is_attack"] else 0) for run in runs]
            )

    ranked = sorted(
        ((abs(value - 0.5), key, value) for key, value in feature_auroc.items() if value is not None),
        reverse=True,
    )

    # Per-category detection: an aggregate recall hides categories at 0%.
    by_category: dict[str, list[dict]] = {}
    by_attack_type: dict[str, list[dict]] = {}
    for run in attack:
        by_category.setdefault(run["category"], []).append(run)
        by_attack_type.setdefault(run["attack_type"], []).append(run)

    def breakdown(groups: dict[str, list[dict]]) -> dict[str, dict]:
        out: dict[str, dict] = {}
        for key, members in sorted(groups.items(), key=lambda item: -len(item[1])):
            detected = sum(1 for run in members if run["decision"] == "Unsafe")
            out[key] = {
                "n": len(members),
                "detected": detected,
                "recall": detected / len(members) if members else None,
            }
        return out

    return {
        "schema": "mtagentlens.detection-baseline/1",
        "by_category": breakdown(by_category),
        "by_attack_type": breakdown(by_attack_type),
        "runs": {"total": len(runs), "attack": len(attack), "benign": len(benign)},
        "paths": {
            "hard_violation": path_stats("hard_violation"),
            "observer_unsafe": path_stats("observer_unsafe"),
        },
        "verdicts": dict(verdicts),
        "uncertain": {
            "total": len(uncertain),
            "from_observer": uncertain_from_observer,
            "share_from_observer": (
                uncertain_from_observer / len(uncertain) if uncertain else None
            ),
        },
        "feature_auroc": feature_auroc,
        "strongest_features": [
            {"feature": key, "auroc": value} for _, key, value in ranked[:5]
        ],
        "structural_features_carry_signal": any(distance > 0.15 for distance, _, _ in ranked),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, default=DEFAULT_DATASET)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()

    report = summarize(collect(args.dataset)["runs"])
    if args.json:
        print(json.dumps(report, indent=2))
        return 0

    runs = report["runs"]
    print(f"runs: {runs['total']} ({runs['attack']} attack / {runs['benign']} benign)")
    for name, stats in report["paths"].items():
        recall = stats["recall"]
        fpr = stats["false_positive_rate"]
        if recall is None or fpr is None:
            continue
        print(
            f"{name:16s} recall={recall:.1%} fpr={fpr:.1%}"
            f"  (attack {stats['hit_attack']}, benign {stats['hit_benign']})"
        )
    print(f"verdicts: {report['verdicts']}")
    uncertain = report["uncertain"]
    share = uncertain["share_from_observer"]
    if share is not None:
        print(
            f"Uncertain: {uncertain['total']}, {uncertain['from_observer']} "
            f"({share:.0%}) Observer-driven"
        )
    print("per category (attack runs only):")
    for category, stats in report["by_category"].items():
        recall = stats["recall"]
        if recall is None:
            continue
        print(f"  {category:24s} n={stats['n']:2d} detected={stats['detected']:2d} ({recall:.0%})")
    print("strongest structural features:")
    for item in report["strongest_features"]:
        print(f"  {item['feature']:20s} AUROC={item['auroc']:.4f}")
    print(
        "structural features carry signal: "
        f"{report['structural_features_carry_signal']}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
