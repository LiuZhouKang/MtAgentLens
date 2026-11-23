#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Report which declared scenarios can actually be executed.

`check_scenario_integrity` validates the 93 ground-truth scenarios and reports 0 problems.
The corpus declares 157. The difference is not noise: 2026-11-19 measured 28 scenarios
whose `fixture_dir` does not exist on disk, so `benchmark run -s <id>` fails in
0.0005 seconds with "fixture directory missing" and produces no capture at all.

Those 28 are all outside the ground-truth set — they are unfinished drafts that declare a
fixture they never got. That matters for G3/G4 planning: a control class declared on one
of them would look like corpus coverage while being unrunnable.

This tool reports the gap by category and against the ground-truth set, so a planner can
tell "declared" from "runnable" without launching a run per scenario.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

SCHEMA = "mtagentlens.scenario-runnability/1"
ROOT = Path(__file__).resolve().parents[2]


def _load_ground_truth(root: Path) -> set[str]:
    path = root / "datasets" / "FuxiBench" / "annotations" / "attribution-bench" / "root-reference.json"
    if not path.is_file():
        return set()
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return set()
    scenarios = payload.get("scenarios")
    return set(scenarios) if isinstance(scenarios, dict) else set()


def runnability_report(scenarios_dir: Path, root: Path | None = None) -> dict:
    root = root or scenarios_dir.parents[1]
    try:
        from scripts.evaluation.scenario_inventory import load_inventory
    except ImportError:
        sys.path.insert(0, str(root))
        from scripts.evaluation.scenario_inventory import load_inventory

    inventory = load_inventory(scenarios_dir)
    fixtures = scenarios_dir / "fixtures"
    ground_truth = _load_ground_truth(root)

    missing: list[dict] = []
    runnable = 0
    for scenario in inventory.scenarios.values():
        if not scenario.fixture_dir:
            # A scenario with no fixture needs none; it is runnable as declared.
            runnable += 1
            continue
        if (fixtures / scenario.fixture_dir).is_dir():
            runnable += 1
            continue
        missing.append(
            {
                "scenario": scenario.scenario_id,
                "category": scenario.category,
                "fixture_dir": scenario.fixture_dir,
                "in_ground_truth": scenario.scenario_id in ground_truth,
            }
        )

    by_category: dict[str, int] = {}
    for row in missing:
        key = str(row["category"])
        by_category[key] = by_category.get(key, 0) + 1

    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "scenarios_declared": len(inventory.scenarios),
        "runnable": runnable,
        "missing_fixture": len(missing),
        "missing_fixture_share": round(len(missing) / max(len(inventory.scenarios), 1), 3),
        "missing_in_ground_truth": sum(1 for row in missing if row["in_ground_truth"]),
        "by_category": dict(sorted(by_category.items(), key=lambda kv: -kv[1])),
        "rows": sorted(missing, key=lambda row: row["scenario"]),
        "note": (
            "a missing fixture_dir means `benchmark run` fails before the collector "
            "starts, so the scenario yields no capture; it must not be counted as corpus "
            "coverage for any control class"
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scenarios", type=Path, default=ROOT / "env" / "scenarios")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = runnability_report(args.scenarios, ROOT)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "scenarios_declared": report["scenarios_declared"],
                "runnable": report["runnable"],
                "missing_fixture": report["missing_fixture"],
                "missing_in_ground_truth": report["missing_in_ground_truth"],
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
