#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Where the G4 cohort is actually missing: unannotated scenarios, not absent ones.

`g4_root_audit` reproduces the root-only result (n=22, root@1=0.227) and reports
that it is indistinguishable from the 1/3 random floor (p=0.90). The natural next
step looked like "collect more attack samples" — but the dataset already holds far
more scenarios than the reference covers. This tool measures that gap so the
choice between *capturing* and *annotating* is made on data.

Measured 2026-11-19:

    traces/ holds 98 attack scenario directories
    root-reference.json annotates 22 attack scenarios (23 multi_agent_attack + 7 benign)
    76 attack scenarios have no reference entry at all
    annotation coverage is 0/6 c2_backdoor, 0/7 credential_theft, 0/26 grey_zone, ...

So G4's sample ceiling is set by annotation, not by capture. That changes the
work: annotating 76 existing scenarios is a review task with a known denominator,
whereas capturing hundreds more is open-ended.

What this tool does NOT do: it does not annotate anything, and it does not claim
the 76 unannotated scenarios are usable as-is (their traces must exist and be
complete). It reports coverage only.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-cohort-coverage/1"
ROOT = Path(__file__).resolve().parents[2]


def scenario_dirs(traces_root: Path) -> dict[str, set[str]]:
    """Map category -> set of scenario directory names that contain files."""
    try:
        from .scenario_inventory import traced_by_category
    except ImportError:
        sys.path.insert(0, str(ROOT))
        from scripts.evaluation.scenario_inventory import traced_by_category
    return traced_by_category(traces_root)


def coverage_report(traces_root: Path, reference_path: Path) -> dict:
    reference = json.loads(reference_path.read_text(encoding="utf-8"))
    scenarios = reference.get("scenarios") or {}
    labeled = {str(name) for name in scenarios}
    attack_labeled = {
        name for name, entry in scenarios.items() if entry.get("label") == "attack"
    }

    by_category = scenario_dirs(traces_root)
    rows = []
    total_ids = 0
    total_labeled = 0
    for category, ids in sorted(by_category.items()):
        covered = len(ids & labeled)
        total_ids += len(ids)
        total_labeled += covered
        rows.append(
            {
                "category": category,
                "scenarios": len(ids),
                "annotated": covered,
                "unannotated": len(ids) - covered,
                "coverage": round(covered / len(ids), 3) if ids else 0.0,
            }
        )

    attack_ids = {
        scenario_id
        for category, ids in by_category.items()
        if category != "benign"
        for scenario_id in ids
    }
    return {
        "schema": SCHEMA,
        "reference_scenarios": len(scenarios),
        "reference_attack_scenarios": len(attack_labeled),
        "trace_scenarios": total_ids,
        "trace_attack_scenarios": len(attack_ids),
        "annotated_scenarios": total_labeled,
        "unannotated_attack_scenarios": len(attack_ids - labeled),
        "by_category": rows,
        "bottleneck": "annotation" if len(attack_ids) > len(attack_labeled) else "capture",
        "note": (
            "G4 sample size is limited by how many scenarios the reference annotates, "
            "not by how many traces exist. Unannotated traces are not usable as ground "
            "truth until reviewed."
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--traces",
        type=Path,
        default=ROOT / "datasets" / "FuxiBench" / "traces",
    )
    parser.add_argument(
        "--reference",
        type=Path,
        default=(
            ROOT
            / "datasets"
            / "FuxiBench"
            / "annotations"
            / "attribution-bench"
            / "root-reference.json"
        ),
    )
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = coverage_report(args.traces, args.reference)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "bottleneck": report["bottleneck"],
                "trace_attack_scenarios": report["trace_attack_scenarios"],
                "reference_attack_scenarios": report["reference_attack_scenarios"],
                "unannotated_attack_scenarios": report["unannotated_attack_scenarios"],
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
