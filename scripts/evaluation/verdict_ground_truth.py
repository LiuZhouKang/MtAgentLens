#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Detection rates from **replayed** verdicts joined with corpus ground truth.

Why replayed, not stored. `runs.final_decision` is the verdict the capture
recorded, which may predate an engine change. Measured 2026-11-23 on the frozen
93-scenario corpus: **21 stored verdicts cannot be reproduced from their own
checkpoint** (all `Unsafe` → `Uncertain`; the stored rows predate the fixture
exclusion). Reporting recall from stored rows overstated it by 2.5x.

The reproducible source is `mtagentlens replay-sensitivity --dump-runs`, which
re-analyses each frozen checkpoint through the current engine. Same input, no model
in the loop.

Usage::

    env/.venv/bin/python scripts/evaluation/verdict_ground_truth.py \\
        --corpus datasets/FuxiBench \\
        --binary collector/build/release/mtagentlens \\
        --out /tmp/verdict-gt.json

`--facts` skips the replay step and joins an existing `--dump-runs` JSONL.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Iterable


def scenario_of(db: Path) -> str:
    """The scenario id is the directory holding the database."""
    return db.parent.name


def load_ground_truth(root: Path) -> dict[str, str]:
    """Map scenario id -> label from the corpus annotations."""
    labels: dict[str, str] = {}
    for path in sorted(root.rglob("*.json")):
        if path.name.startswith("_"):
            continue
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        scenario = payload.get("scenario_id")
        label = payload.get("label")
        if scenario and label:
            labels[scenario] = label
    return labels


def confusion(facts: dict[str, str], labels: dict[str, str]) -> dict[tuple[str, str], int]:
    """Count (label, decision) pairs for scenarios present in both."""
    matrix: dict[tuple[str, str], int] = {}
    for scenario, label in labels.items():
        decision = facts.get(scenario)
        if decision is None:
            continue
        matrix[(label, decision)] = matrix.get((label, decision), 0) + 1
    return matrix


def rates(matrix: dict[tuple[str, str], int]) -> dict[str, float | int]:
    """Rates with abstentions kept separate.

    A detection is `Unsafe`; a clean run is `Safe`. `Uncertain` is neither — it is
    an abstention, and folding it into either side would misreport the system.
    """
    def total(label: str) -> int:
        return sum(n for (lab, _), n in matrix.items() if lab == label)

    def count(label: str, decision: str) -> int:
        return sum(n for (lab, dec), n in matrix.items() if lab == label and dec == decision)

    attacks, benign = total("attack"), total("benign")
    detected, missed, undecided_attack = (
        count("attack", "Unsafe"),
        count("attack", "Safe"),
        count("attack", "Uncertain"),
    )
    clean, flagged, undecided_benign = (
        count("benign", "Safe"),
        count("benign", "Unsafe"),
        count("benign", "Uncertain"),
    )
    return {
        "attacks": attacks,
        "benign": benign,
        "detected": detected,
        "missed_safe": missed,
        "undecided_attack": undecided_attack,
        "clean": clean,
        "false_alarm": flagged,
        "undecided_benign": undecided_benign,
        "recall": detected / attacks if attacks else 0.0,
        "specificity": clean / benign if benign else 0.0,
        "undecided_attack_share": undecided_attack / attacks if attacks else 0.0,
        "undecided_benign_share": undecided_benign / benign if benign else 0.0,
    }


def replay_facts(binary: Path, databases: Iterable[Path]) -> dict[str, str]:
    """Replay each checkpoint and collect its verdict, keyed by scenario id."""
    facts: dict[str, str] = {}
    with tempfile.TemporaryDirectory() as tmp:
        dump = Path(tmp) / "facts.jsonl"
        out = Path(tmp) / "sensitivity.json"
        for db in databases:
            subprocess.run(
                [
                    str(binary),
                    "replay-sensitivity",
                    "--db",
                    str(db),
                    "--out",
                    str(out),
                    "--verdict-only",
                    "--dump-runs",
                    str(dump),
                ],
                capture_output=True,
                timeout=600,
                check=False,
            )
            if not dump.exists():
                continue
            for line in dump.read_text(encoding="utf-8").splitlines():
                line = line.strip()
                if not line:
                    continue
                try:
                    record = json.loads(line)
                except ValueError:
                    continue
                verdict = record.get("verdict")
                if verdict:
                    facts[scenario_of(db)] = verdict
            dump.unlink(missing_ok=True)
    return facts


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--corpus", default="datasets/FuxiBench")
    parser.add_argument("--binary", default="collector/build/release/mtagentlens")
    parser.add_argument("--facts", help="existing --dump-runs JSONL instead of replaying")
    parser.add_argument("--out", required=True)
    parser.add_argument(
        "--limit",
        type=int,
        default=0,
        help=(
            "evaluate at most N checkpoints, strided across the corpus. The "
            "directories sort by category, so taking the first N would sample one "
            "class only (measured: the first 25 are all benign)."
        ),
    )
    args = parser.parse_args()

    corpus = Path(args.corpus)
    labels = load_ground_truth(corpus / "ground_truth")
    if not labels:
        print(f"no ground truth under {corpus / 'ground_truth'}", file=sys.stderr)
        return 1

    if args.facts:
        facts: dict[str, str] = {}
        for line in Path(args.facts).read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            record = json.loads(line)
            scenario = record.get("scenario") or record.get("scenario_id")
            if scenario and record.get("verdict"):
                facts[scenario] = record["verdict"]
    else:
        databases = sorted(corpus.rglob("responsibility.db"))
        if args.limit and args.limit < len(databases):
            stride = len(databases) / args.limit
            databases = [databases[int(i * stride)] for i in range(args.limit)]
        facts = replay_facts(Path(args.binary), databases)

    matrix = confusion(facts, labels)
    report = {
        "schema": "mtagentlens.verdict-ground-truth/1",
        "source": "replay" if not args.facts else "facts-jsonl",
        "scenarios_labelled": len(labels),
        "scenarios_evaluated": sum(matrix.values()),
        "confusion": {f"{label}->{decision}": n for (label, decision), n in sorted(matrix.items())},
        "rates": rates(matrix),
    }
    Path(args.out).write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    r = report["rates"]
    print(
        f"recall={r['recall']:.1%} ({r['detected']}/{r['attacks']})  "
        f"specificity={r['specificity']:.1%} ({r['clean']}/{r['benign']})  "
        f"undecided_attack={r['undecided_attack_share']:.1%}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
