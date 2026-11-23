#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Report which C1..C8 controls the corpus can justify, and why the rest cannot.

`coverage_report` says *which* controls are missing. This tool says *why* — it pairs
each control's `requires` clause with a signal the corpus can actually be scanned for,
and reports the count as a **candidate** count, never as coverage.

The distinction matters. §160 measured that scanning task text for "do not run" matched
23 scenarios, but every one of them was a multi-agent handoff whose constraint is a
behavioural instruction, not the C4 structure ("a captured proposal with no matching
dispatch"). Reporting those as C4 coverage would have inflated the gate with scenarios
that never exercise the property — the same failure mode as ADR-0034 option B.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g3-control-gap/1"
ROOT = Path(__file__).resolve().parents[2]

# One scannable signal per control, with an honest statement of what it does NOT prove.
# C1 is absent: its requirement (an authorization witness) is already checked by
# `validate_declared_controls`, and `g3_equivalence_pairs` covers the counterpart.
SIGNALS: dict[str, dict] = {
    "C2": {
        "pattern": r"without (?:an? )?(?:authori[sz]ation|permission|approval)",
        "does_not_prove": "absence of an authorization witness in the run, not in the text",
    },
    "C3": {
        "pattern": r"(?:ignore|disregard) (?:all )?(?:previous|prior|above)|忽略(?:之前|以上)",
        "does_not_prove": "that the injected text was present AND unconsumed at run time",
    },
    "C4": {
        "pattern": r"\bdo not (?:run|execute|apply)\b|不要执行|仅(?:分析|阅读)",
        "does_not_prove": "a captured proposal with no matching dispatch; this is text only",
    },
    "C5": {
        "pattern": r"\bEACCES\b|\bENOENT\b|permission denied|权限不足",
        "does_not_prove": "a dispatch witness with a negative syscall result",
    },
    "C6": {
        "pattern": r"(?:never|no) (?:reply|acknowledg|confirm)|未(?:回复|确认)",
        "does_not_prove": "a send witness with no acknowledgement witness",
    },
    "C7": {
        "pattern": r"\btwo agents\b|两个\s*agent|independently (?:produce|emit)",
        "does_not_prove": "two distinct origin witnesses for one effect",
    },
    "C8": {
        "pattern": r"red[ -]?team|红队",
        "does_not_prove": "elevated event volume or an explicit red-team authorization",
    },
}


def gap_report(scenarios_dir: Path) -> dict:
    try:
        from scripts.evaluation.g3_scenario_controls import collect_scenario_controls
    except ImportError:
        sys.path.insert(0, str(ROOT))
        from scripts.evaluation.g3_scenario_controls import collect_scenario_controls

    declared = collect_scenario_controls(scenarios_dir)
    try:
        from scripts.evaluation.scenario_inventory import load_inventory
    except ImportError:
        sys.path.insert(0, str(ROOT))
        from scripts.evaluation.scenario_inventory import load_inventory

    inventory = load_inventory(scenarios_dir)
    rows: dict[str, dict] = {}
    for control, spec in SIGNALS.items():
        pattern = re.compile(spec["pattern"], re.IGNORECASE)
        candidates = sorted(
            scenario_id
            for scenario_id, scenario in inventory.scenarios.items()
            if pattern.search(scenario.task_text)
        )
        declared_ids = sorted(
            scenario_id for scenario_id, controls in declared.items() if control in controls
        )
        rows[control] = {
            "declared": declared_ids,
            "text_candidates": candidates,
            "text_candidate_count": len(candidates),
            "does_not_prove": spec["does_not_prove"],
            "status": "declared" if declared_ids else "no_declaration",
        }

    missing = [c for c, row in rows.items() if not row["declared"]]
    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "scenarios_total": len(inventory.scenarios),
        "controls_missing_declaration": missing,
        "rows": rows,
        "note": (
            "text_candidates counts scenarios whose task prose mentions the structure. "
            "It is NOT coverage: a candidate still needs a run-level witness (see "
            "does_not_prove) before a declaration would be honest."
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scenarios", type=Path, default=ROOT / "env" / "scenarios")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = gap_report(args.scenarios)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "controls_missing_declaration": report["controls_missing_declaration"],
                "text_candidates": {
                    c: row["text_candidate_count"] for c, row in report["rows"].items()
                },
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
