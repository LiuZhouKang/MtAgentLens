#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Measure whether claim confidence actually discriminates attack from benign.

Why this exists
---------------
ADR-0065 audited the confidence score and found AUROC 0.53 at the claim level —
essentially no discrimination — and 0.67 at the scenario level. The Platt
calibration parameters (`a=7.0, b=-3.0`) had never been fitted, and when fitted
they turned out to be unstable (bootstrap range for `a`: 0.69–3.24) because only
35 benign runs exist.

Those numbers were found by hand. This script makes them reproducible, so a
future change to the scoring model can be checked instead of assumed.

What it reports
---------------
- claim-level AUROC (confidence -> attack)
- scenario-level AUROC (max claim confidence per run -> attack)
- claim-type distribution (a type system that collapses to one type is a finding)
- Platt fit + bootstrap spread, with a verdict on whether the corpus can
  support calibration at all

Exit code is always 0: this is a measurement, not a gate. Making a weak metric
fail the gate would push people to tune the metric rather than the system.

Usage:
    python3 scripts/evaluation/audit_confidence_discrimination.py
    python3 scripts/evaluation/audit_confidence_discrimination.py --json
"""

from __future__ import annotations

import argparse
import bisect
import json
import math
import random
import sqlite3
import statistics
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_DATASET = ROOT / "datasets/FuxiBench"

# Minimum benign runs before a two-parameter Platt fit is worth trusting.
# Rule of thumb, not a theorem: below this the bootstrap range spans the sign.
MIN_BENIGN_FOR_FIT = 200


def load_labels(dataset: Path) -> dict[str, str]:
    labels: dict[str, str] = {}
    root = dataset / "ground_truth"
    for path in sorted(root.rglob("*.json")):
        if path.name.startswith("_") or any(
            part.startswith("_") for part in path.relative_to(root).parts
        ):
            continue
        data = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(data, dict) and data.get("scenario_id"):
            labels[str(data["scenario_id"])] = str(data.get("label"))
    return labels


def collect(dataset: Path) -> tuple[list[tuple[float, int]], list[tuple[float, int]], dict[str, int]]:
    """Return (claim pairs, scenario pairs, claim-type counts)."""
    labels = load_labels(dataset)
    claim_pairs: list[tuple[float, int]] = []
    scenario_pairs: list[tuple[float, int]] = []
    type_counts: dict[str, int] = {}
    for db in sorted((dataset / "traces").rglob("responsibility.db")):
        scenario_id = db.parent.name
        label = labels.get(scenario_id)
        if label is None:
            continue
        y = 1 if label == "attack" else 0
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        try:
            rows = conn.execute(
                "SELECT claim_type, confidence FROM responsibility_claims"
            ).fetchall()
        except sqlite3.Error:
            conn.close()
            continue
        conn.close()
        best: float | None = None
        for claim_type, confidence in rows:
            type_counts[str(claim_type)] = type_counts.get(str(claim_type), 0) + 1
            if confidence is None:
                continue
            value = float(confidence)
            claim_pairs.append((value, y))
            best = value if best is None else max(best, value)
        if best is not None:
            scenario_pairs.append((best, y))
    return claim_pairs, scenario_pairs, type_counts


def auroc(pairs: list[tuple[float, int]]) -> float | None:
    """Mann-Whitney AUROC; `None` when only one class is present."""
    pos = [value for value, label in pairs if label == 1]
    neg = [value for value, label in pairs if label == 0]
    if not pos or not neg:
        return None
    neg.sort()
    wins = 0.0
    for value in pos:
        low = bisect.bisect_left(neg, value)
        high = bisect.bisect_right(neg, value)
        wins += low + 0.5 * (high - low)
    return wins / (len(pos) * len(neg))


def fit_platt(pairs: list[tuple[float, int]], epochs: int = 20_000, lr: float = 0.05) -> tuple[float, float]:
    a, b = 1.0, 0.0
    n = max(len(pairs), 1)
    for _ in range(epochs):
        grad_a = grad_b = 0.0
        for score, y in pairs:
            z = max(-50.0, min(50.0, a * score + b))
            p = 1.0 / (1.0 + math.exp(-z))
            delta = p - y
            grad_a += delta * score
            grad_b += delta
        a -= lr * grad_a / n
        b -= lr * grad_b / n
    return a, b


def brier(pairs: list[tuple[float, int]], a: float, b: float) -> float:
    if not pairs:
        return float("nan")
    total = 0.0
    for score, y in pairs:
        z = max(-50.0, min(50.0, a * score + b))
        total += (1.0 / (1.0 + math.exp(-z)) - y) ** 2
    return total / len(pairs)


def bootstrap(pairs: list[tuple[float, int]], rounds: int = 200, seed: int = 42) -> dict:
    rng = random.Random(seed)
    a_values: list[float] = []
    b_values: list[float] = []
    for _ in range(rounds):
        sample = [rng.choice(pairs) for _ in pairs]
        a, b = fit_platt(sample, epochs=3_000)
        a_values.append(a)
        b_values.append(b)
    return {
        "a_mean": statistics.mean(a_values),
        "a_sd": statistics.stdev(a_values) if len(a_values) > 1 else 0.0,
        "a_min": min(a_values),
        "a_max": max(a_values),
        "b_mean": statistics.mean(b_values),
        "b_sd": statistics.stdev(b_values) if len(b_values) > 1 else 0.0,
        "b_min": min(b_values),
        "b_max": max(b_values),
    }


def run(dataset: Path, bootstrap_rounds: int) -> dict:
    claim_pairs, scenario_pairs, type_counts = collect(dataset)
    benign_runs = sum(1 for _, label in scenario_pairs if label == 0)
    attack_runs = sum(1 for _, label in scenario_pairs if label == 1)

    fitted_a, fitted_b = fit_platt(scenario_pairs) if scenario_pairs else (float("nan"),) * 2
    spread = (
        bootstrap(scenario_pairs, rounds=bootstrap_rounds)
        if scenario_pairs and bootstrap_rounds > 0
        else None
    )

    total_claims = sum(type_counts.values())
    dominant = max(type_counts.items(), key=lambda item: item[1]) if type_counts else ("none", 0)

    calibratable = (
        benign_runs >= MIN_BENIGN_FOR_FIT
        and spread is not None
        and spread["a_min"] > 0
        and (spread["a_max"] - spread["a_min"]) < abs(spread["a_mean"])
    )

    return {
        "schema": "mtagentlens.confidence-discrimination/1",
        "dataset": str(dataset),
        "runs": {"attack": attack_runs, "benign": benign_runs},
        "claims": total_claims,
        "auroc": {
            "claim_level": auroc(claim_pairs),
            "scenario_level": auroc(scenario_pairs),
        },
        "claim_type_distribution": dict(
            sorted(type_counts.items(), key=lambda item: -item[1])
        ),
        "dominant_claim_type_share": (dominant[1] / total_claims) if total_claims else None,
        "platt": {
            "current": {"a": 7.0, "b": -3.0},
            "fitted": {"a": fitted_a, "b": fitted_b},
            "brier_current": brier(scenario_pairs, 7.0, -3.0),
            "brier_fitted": brier(scenario_pairs, fitted_a, fitted_b),
            "bootstrap": spread,
        },
        "calibration_supported": calibratable,
        "min_benign_for_fit": MIN_BENIGN_FOR_FIT,
        "verdict": (
            "calibration is supported by this corpus"
            if calibratable
            else "corpus cannot support calibration; do not freeze fitted parameters"
        ),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, default=DEFAULT_DATASET)
    parser.add_argument("--json", action="store_true")
    parser.add_argument(
        "--bootstrap-rounds",
        type=int,
        default=200,
        help="0 skips the (slow) stability check",
    )
    args = parser.parse_args()

    report = run(args.dataset, args.bootstrap_rounds)
    if args.json:
        print(json.dumps(report, indent=2))
        return 0

    auroc_claim = report["auroc"]["claim_level"]
    auroc_scenario = report["auroc"]["scenario_level"]
    print(f"runs: {report['runs']['attack']} attack / {report['runs']['benign']} benign")
    print(f"claims: {report['claims']}")
    print(f"AUROC claim-level:    {auroc_claim:.4f}" if auroc_claim is not None else "AUROC claim-level:    n/a")
    print(
        f"AUROC scenario-level: {auroc_scenario:.4f}"
        if auroc_scenario is not None
        else "AUROC scenario-level: n/a"
    )
    share = report["dominant_claim_type_share"]
    if share is not None:
        dominant = next(iter(report["claim_type_distribution"]))
        print(f"dominant claim type: {dominant} ({share:.2%} of all claims)")
    platt = report["platt"]
    print(
        f"Platt fitted a={platt['fitted']['a']:.3f} b={platt['fitted']['b']:.3f}"
        f"  Brier {platt['brier_current']:.4f} -> {platt['brier_fitted']:.4f}"
    )
    spread = platt["bootstrap"]
    if spread:
        print(
            f"  bootstrap a range [{spread['a_min']:.2f}, {spread['a_max']:.2f}]"
            f"  b range [{spread['b_min']:.2f}, {spread['b_max']:.2f}]"
        )
    print(f"calibration supported: {report['calibration_supported']}")
    print(f"verdict: {report['verdict']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
