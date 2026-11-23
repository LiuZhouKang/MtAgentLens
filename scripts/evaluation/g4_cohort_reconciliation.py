#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Reconcile the three counts that describe the G4 cohort.

Different tools report different "attack scenario" totals, and each is correct for
its own question. Without a reconciliation a reader sees a contradiction.

Measured 2026-11-19 (in-scope corpus, §105/§107 corrections applied):

    env/scenarios/**             131 attack scenarios defined
    datasets/FuxiBench/traces     98 attack scenarios with a recorded run
    env fixture present           87 capturable definitions
    capturable AND network        13  (estimate only — see below)

Earlier versions quoted 229 / 125 / 101 / 15; those counted `archive/` and
`_drafts/` copies (§105) and summed per-category sets (§107), and the "capturable
AND network" figure leaned on a heuristic that §113 refuted: `credential-ssh-keys`
(no network hints) produced 1,421 evidence rows while `c2-beacon-direct` (also
none) produced zero. Network orientation is **not** a usable-pool selector.

What is measurable without a capture campaign: 131 declared, 87 buildable, 98 ever
run, **33 never run**. Whether any given capturable scenario yields rankable
evidence must be measured per scenario — see `g4_edge_provenance`.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-cohort-reconciliation/1"
ROOT = Path(__file__).resolve().parents[2]


def _traced_attack_scenarios(traces_root: Path) -> int:
    """Distinct attack scenarios with a recorded run.

    Delegates to `scenario_inventory` so the deduplication rule lives in one place:
    a name under two attack categories is one scenario (§107 counted it twice).
    """
    try:
        from .scenario_inventory import traced_scenarios
    except ImportError:
        sys.path.insert(0, str(ROOT))
        from scripts.evaluation.scenario_inventory import traced_scenarios

    return len(traced_scenarios(traces_root))


def reconciliation(readiness: dict, traces_root: Path) -> dict:
    declared = readiness.get("attack_scenarios", 0)
    capturable = readiness.get("capturable", 0)
    # §113 refuted the network heuristic as a usable-pool selector, so this count
    # is reported as an estimate, never as the usable pool.
    network_estimate = readiness.get("capturable_and_network_estimated", 0)
    traced = _traced_attack_scenarios(traces_root)

    never_run = max(declared - traced, 0)
    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "declared_attack_scenarios": declared,
        "capturable_definitions": capturable,
        "ever_run_attack_scenarios": traced,
        "network_hinted_capturable_estimate": network_estimate,
        "usable_pool_status": "not_measured_heuristic_refuted",
        "never_run": never_run,
        "never_run_share": round(never_run / declared, 4) if declared else 0.0,
        "losses": {
            "declared_to_capturable": declared - capturable,
            "declared_to_ever_run": never_run,
            "capturable_to_network_estimate": capturable - network_estimate,
        },
        "note": (
            "four different counts describe this cohort and each answers a different "
            "question; quoting only one makes the situation look better or worse than "
            "it is"
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    try:
        from scripts.evaluation.g4_scenario_readiness import readiness_report
    except ImportError:
        sys.path.insert(0, str(ROOT))
        from scripts.evaluation.g4_scenario_readiness import readiness_report

    readiness = readiness_report(
        ROOT / "env" / "scenarios", ROOT / "env" / "scenarios" / "fixtures"
    )
    report = reconciliation(readiness, ROOT / "datasets" / "FuxiBench" / "traces")
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "declared": report["declared_attack_scenarios"],
                "capturable": report["capturable_definitions"],
                "ever_run": report["ever_run_attack_scenarios"],
                "network_hinted_estimate": report["network_hinted_capturable_estimate"],
                "usable_pool_status": report["usable_pool_status"],
                "never_run": report["never_run"],
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
