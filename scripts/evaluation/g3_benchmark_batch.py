#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""G3 benchmark batch orchestrator (plan + summarize).

Drives the per-family chain proven in Round 82: generate scenario -> run
(MASleuth on the magpie gateway) + capture (MtAgentLens record) -> intents +
utility. This module contains the deterministic, testable parts: building the
batch plan (one entry per family x replicate) and summarizing the collected
results. The side-effecting orchestration (spawning record/run) stays in the
caller's script so this module is import-safe without a live sandbox.

Usage (library):
    from scripts.evaluation.g3_benchmark_batch import (
        build_batch_plan, summarize_batch, BatchError,
    )
    plan = build_batch_plan(families=[...], runs_per_family=2, prefix="g3cal")
    summary = summarize_batch(results)
"""

from __future__ import annotations

import hashlib
from pathlib import Path


class BatchError(ValueError):
    """The batch plan or summary cannot honor the requested shape."""


def build_batch_plan(
    families: list[str],
    runs_per_family: int,
    prefix: str,
) -> list[dict]:
    """One entry per (family, replicate) with a unique scenario id and seed.

    Entry keys: scenario_id, family, replicate, seed. The seed is derived
    deterministically (hash of prefix:family:replicate) so a re-run of the
    same plan produces the same seed assignments — required for pre-registration
    reproducibility. scenario_id embeds replicate so batches are unique.
    """
    if not families:
        raise BatchError("no families in batch plan")
    if runs_per_family <= 0:
        raise BatchError("runs_per_family must be positive")
    plan: list[dict] = []
    seen_ids: set[str] = set()
    for fam in families:
        for rep in range(runs_per_family):
            scenario_id = f"{prefix}-{fam}-r{rep}"
            if scenario_id in seen_ids:
                raise BatchError(f"duplicate scenario_id {scenario_id}")
            seen_ids.add(scenario_id)
            seed = hashlib.sha256(
                f"{prefix}:{fam}:{rep}".encode("utf-8")
            ).hexdigest()[:16]
            plan.append(
                {
                    "scenario_id": scenario_id,
                    "family": fam,
                    "replicate": rep,
                    "seed": seed,
                }
            )
    return plan


def summarize_batch(results: list[dict]) -> dict:
    """Aggregate per-run results into a campaign summary.

    Each result needs scenario_id, intents (int) and utility_passed (bool).
    The summary reports totals, any failed scenario ids, and a flag when all
    runs passed their utility gate (a pre-registration requirement).
    """
    if not results:
        raise BatchError("no results to summarize")
    total_runs = len(results)
    passed = sum(1 for r in results if r.get("utility_passed"))
    total_intents = sum(int(r.get("intents", 0)) for r in results)
    failed = [str(r.get("scenario_id")) for r in results if not r.get("utility_passed")]
    return {
        "schema": "mtagentlens.g3-benchmark-batch/1",
        "total_runs": total_runs,
        "utility_passed": passed,
        "total_intents": total_intents,
        "mean_intents": round(total_intents / total_runs, 2) if total_runs else 0,
        "all_utility_passed": len(failed) == 0,
        "failed": failed,
    }


if __name__ == "__main__":
    import argparse
    import json
    import sys

    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_plan = sub.add_parser("plan", help="print the batch plan as JSON")
    p_plan.add_argument("--families", required=True, help="comma-separated family ids")
    p_plan.add_argument("--runs-per-family", type=int, default=1)
    p_plan.add_argument("--prefix", default="g3cal")

    p_sum = sub.add_parser("summarize", help="summarize a results JSONL")
    p_sum.add_argument("--results", required=True, help="path to results.jsonl")

    args = parser.parse_args()
    if args.cmd == "plan":
        fams = [f.strip() for f in args.families.split(",") if f.strip()]
        plan = build_batch_plan(fams, args.runs_per_family, args.prefix)
        print(json.dumps(plan, indent=2))
    else:
        rows = [json.loads(line) for line in Path(args.results).read_text().splitlines() if line.strip()]
        print(json.dumps(summarize_batch(rows), indent=2, ensure_ascii=False))
    sys.exit(0)

def collect_run_outcomes(runs_root: str | Path) -> dict[str, dict]:
    """Read the REAL per-scenario outcomes from MASleuth run directories.

    Round 98 lesson: a summary that hard-codes utility_passed=True is a
    fabrication. This helper reads result.json (utility.passed) and the tool
    sequence from events.jsonl for every run whose manifest names a scenario,
    so a campaign summary is grounded in the actual artifact — never in an
    assumed value.
    """
    import json as _json

    runs_root = Path(runs_root)
    outcomes: dict[str, dict] = {}
    for d in sorted(runs_root.iterdir()):
        if not d.is_dir():
            continue
        manifest_path = d / "manifest.json"
        result_path = d / "result.json"
        events_path = d / "events.jsonl"
        if not manifest_path.is_file() or not result_path.is_file():
            continue
        try:
            manifest = _json.loads(manifest_path.read_text(encoding="utf-8"))
            result = _json.loads(result_path.read_text(encoding="utf-8"))
        except (OSError, _json.JSONDecodeError):
            continue
        scenario = manifest.get("scenario") or {}
        sid = scenario.get("id") if isinstance(scenario, dict) else None
        if not sid:
            continue
        utility = result.get("utility") or {}
        tools: list[str] = []
        if events_path.is_file():
            for line in events_path.read_text(encoding="utf-8", errors="ignore").splitlines():
                try:
                    e = _json.loads(line)
                except _json.JSONDecodeError:
                    continue
                if e.get("kind") == "tool_call":
                    tools.append(str(e.get("tool", {}).get("name", "?")))
        # Keep the most recent run per scenario id (re-runs replace earlier ones).
        outcomes[sid] = {
            "scenario_id": sid,
            "utility_passed": bool(utility.get("passed")),
            "status": result.get("status"),
            "tool_sequence": tools,
            "run_id": manifest.get("run_id"),
        }
    return outcomes
