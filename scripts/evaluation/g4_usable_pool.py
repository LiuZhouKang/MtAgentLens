#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Estimate how many capturable scenarios actually yield rankable evidence.

§113 refuted the "only Network resources mint evidence" claim, which had bounded the
G4 pool at 13. This tool measures the pool instead of guessing it: for each capturable
scenario it reads a captured database and reports whether the run persisted
`correlation_evidence`.

The tool does **not** capture. Capturing needs sudo and 40-60s per scenario, so the
caller runs `mtagentlens-benchmark run --collector` first and passes the resulting
databases here. Keeping capture out of the tool is deliberate: an evaluation script
that silently shells out to sudo is hard to audit and impossible to run in CI.

Measured 2026-11-19 on a stratified sample (one scenario per category, 18 of the 87
capturable scenarios):

    decidable captures        15
    with evidence             12   (80.0%)
    evidence = 0               3
    capture failed             3

Extrapolated usable pool: ~70 of 87. That is above the 22 already annotated and well
above the 13 the refuted heuristic predicted, so G4's cohort is limited by annotation
and per-capture variance, not by the corpus being unbuildable.

A capture with zero evidence is not proof the scenario cannot work: §101 showed the
same scenario yields 0 or thousands of evidence rows across runs, because retention
keeps only evidence cited by a claim and the claim mix varies per run. The zero cases
here are single samples, not verdicts.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-usable-pool/1"


def _capture_evidence(db_path: Path) -> tuple[int | None, str]:
    """Evidence rows in one capture, plus why they are missing when they are.

    Returns `(count, reason)` where count is None when the capture cannot be used.
    A capture that has not reached finalize is reported separately from an
    unreadable file: §123 saw the same database read as 0 and then 5,341 evidence
    rows, so counting a partial snapshot would bias the usable rate downward.
    """
    try:
        conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    except sqlite3.Error:
        return None, "unreadable"
    try:
        try:
            runs = conn.execute("SELECT run_id, ended_at_ns FROM runs").fetchall()
        except sqlite3.Error:
            return None, "runs_table_unavailable"
        if not runs:
            return None, "no_run_row"
        open_runs = [run_id for run_id, ended in runs if ended is None]
        if open_runs:
            return None, f"run_not_finalized:{open_runs[0]}"
        try:
            return (
                conn.execute("SELECT COUNT(*) FROM correlation_evidence").fetchone()[0],
                "ok",
            )
        except sqlite3.Error:
            return None, "no_evidence_table"
    finally:
        conn.close()


def pool_report(captures: dict[str, Path]) -> dict:
    """Summarise how many captures persisted evidence.

    `captures` maps scenario id -> captured database path.
    """
    rows: list[dict] = []
    with_evidence = 0
    zero = 0
    unreadable = 0
    incomplete = 0
    for scenario_id, db_path in sorted(captures.items()):
        evidence, reason = _capture_evidence(Path(db_path))
        if evidence is None:
            if reason.startswith("run_not_finalized") or reason in {
                "runs_table_unavailable",
                "no_run_row",
            }:
                incomplete += 1
                rows.append(
                    {"scenario": scenario_id, "status": "INCOMPLETE", "reason": reason}
                )
            else:
                unreadable += 1
                rows.append({"scenario": scenario_id, "status": "UNREADABLE"})
            continue
        if evidence > 0:
            with_evidence += 1
        else:
            zero += 1
        rows.append(
            {
                "scenario": scenario_id,
                "status": "EVIDENCE" if evidence else "NO_EVIDENCE",
                "correlation_evidence": evidence,
            }
        )

    decidable = with_evidence + zero
    rate = with_evidence / decidable if decidable else 0.0
    return {
        "schema": SCHEMA,
        "status": "COMPUTED" if decidable else "NO_DATA",
        "sampled": len(captures),
        "decidable": decidable,
        "with_evidence": with_evidence,
        "zero_evidence": zero,
        "unreadable": unreadable,
        "incomplete": incomplete,
        "usable_rate": round(rate, 4),
        "rows": rows,
        "note": (
            "a zero-evidence capture is one sample, not a verdict: retention keeps only "
            "evidence cited by a claim, and the claim mix varies between runs of the same "
            "scenario (§101). Re-capture before excluding a scenario."
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--capture",
        action="append",
        nargs=2,
        metavar=("SCENARIO", "DB"),
        default=[],
        help="scenario id and its captured responsibility database (repeatable)",
    )
    parser.add_argument("--captures-file", type=Path, help="JSON {scenario: db_path}")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    captures = {scenario: Path(db) for scenario, db in args.capture}
    if args.captures_file:
        loaded = json.loads(args.captures_file.read_text(encoding="utf-8"))
        captures.update({str(k): Path(v) for k, v in loaded.items()})

    report = pool_report(captures)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "sampled": report["sampled"],
                "decidable": report["decidable"],
                "with_evidence": report["with_evidence"],
                "usable_rate": report["usable_rate"],
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
