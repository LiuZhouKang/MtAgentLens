#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Engine-equivalence check: does an engine change alter any replay outcome?

Why this exists. A behavioural fix (e.g. ADR-0043's evidence-gap abstention) is
only acceptable if it is *observationally conservative*: it must not silently
change verdicts on captures that were already analysed. The tempting comparison
— re-capture the same scenarios with the old and new binaries — cannot answer
that question, because the model is non-deterministic: two runs of one scenario
differ in actions by tens of thousands of rows (measured 2026-11-23: 41,652 vs
32,554 actions for the same scenario), which swamps any engine difference.

The deterministic comparison re-analyses the **same frozen checkpoints** with
both engines (`replay-sensitivity --dump-runs`) and compares the per-run facts
field by field. Same input, same evaluator path, no model in the loop.

Usage::

    python3 scripts/evaluation/replay_equivalence.py \\
        --prefix /tmp/replay-prefix.jsonl \\
        --postfix /tmp/replay-postfix.jsonl \\
        --out /tmp/replay-equivalence.json

Exit codes: 0 = identical or only allowed fields differ; 1 = unexpected
difference; 2 = input error.

The "allowed fields" escape hatch exists for changes that are *supposed* to move
one counter (e.g. a fix that legitimately reduces correlation edges). It must be
named explicitly on the command line — a silent allowlist would defeat the
check.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

SCHEMA = "mtagentlens.replay-equivalence/1"

# Fields that describe the analysed outcome. A difference in any of these means
# the engine change is observable and needs an explicit explanation.
OUTCOME_FIELDS = (
    "verdict",
    "branch",
    "score",
    "pbc_edges",
    "graph_edges",
    "evidence",
    "intents",
    "actions",
    "observations",
    "capture_quality_status",
)


def load_facts(path: Path) -> dict[str, dict]:
    """Read a `--dump-runs` JSONL into run_id -> facts, refusing bad input."""
    if not path.is_file():
        raise ValueError(f"missing facts file: {path}")
    facts: dict[str, dict] = {}
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError as error:
            raise ValueError(f"{path}:{number}: {error}") from error
        if row.get("schema") != "mtagentlens.replay-run-facts/1":
            raise ValueError(f"{path}:{number}: unexpected schema {row.get('schema')!r}")
        run_id = row.get("run_id")
        if not run_id:
            raise ValueError(f"{path}:{number}: missing run_id")
        if run_id in facts:
            raise ValueError(f"{path}:{number}: duplicate run_id {run_id}")
        facts[str(run_id)] = row
    if not facts:
        raise ValueError(f"{path}: no runs")
    return facts


def compare(
    prefix: dict[str, dict],
    postfix: dict[str, dict],
    allowed_fields: set[str],
) -> dict:
    """Field-by-field comparison over the runs both engines analysed."""
    common = sorted(set(prefix) & set(postfix))
    only_prefix = sorted(set(prefix) - set(postfix))
    only_postfix = sorted(set(postfix) - set(prefix))

    differences: list[dict] = []
    for run_id in common:
        before, after = prefix[run_id], postfix[run_id]
        changed = {
            field: {"prefix": before.get(field), "postfix": after.get(field)}
            for field in OUTCOME_FIELDS
            if before.get(field) != after.get(field)
        }
        if changed:
            differences.append({"run_id": run_id, "changed": changed})

    unexpected = [
        item
        for item in differences
        if set(item["changed"]) - allowed_fields
    ]
    return {
        "schema": SCHEMA,
        "runs": {
            "common": len(common),
            "only_prefix": only_prefix,
            "only_postfix": only_postfix,
        },
        "outcome_fields": list(OUTCOME_FIELDS),
        "allowed_fields": sorted(allowed_fields),
        "differing_runs": len(differences),
        "unexpected_differing_runs": len(unexpected),
        "differences": differences,
        "verdict": "identical" if not differences else (
            "allowed_differences_only" if not unexpected else "unexpected_difference"
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prefix", required=True, help="baseline engine --dump-runs JSONL")
    parser.add_argument("--postfix", required=True, help="changed engine --dump-runs JSONL")
    parser.add_argument(
        "--allow",
        default="",
        help="comma-separated fields whose difference is expected and explained",
    )
    parser.add_argument("--out", default="", help="write the JSON report here")
    args = parser.parse_args(argv)

    allowed = {field.strip() for field in args.allow.split(",") if field.strip()}
    unknown = allowed - set(OUTCOME_FIELDS)
    if unknown:
        print(f"unknown --allow fields: {sorted(unknown)}", file=sys.stderr)
        return 2
    try:
        prefix = load_facts(Path(args.prefix))
        postfix = load_facts(Path(args.postfix))
    except ValueError as error:
        print(f"replay-equivalence: {error}", file=sys.stderr)
        return 2

    report = compare(prefix, postfix, allowed)
    if args.out:
        Path(args.out).write_text(
            json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
    print(
        f"replay-equivalence: {report['runs']['common']} common runs, "
        f"{report['differing_runs']} differing, verdict={report['verdict']}"
    )
    for item in report["differences"][:10]:
        fields = ", ".join(sorted(item["changed"]))
        print(f"  {item['run_id'][:12]}: {fields}")
    return 0 if report["unexpected_differing_runs"] == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
