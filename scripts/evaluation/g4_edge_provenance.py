#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Why a capture has few evidenced claims: provisional edges outnumber upgraded ones.

§97 measured the same scenario capturing 0 or 2,634 `correlation_evidence` rows
across runs. §98 traced the chain through code:

    graph_builder.rs: `upsert_provisional_pbc` mints PolicyBoundaryCrossing edges
      with `evidence_refs: vec![]` while waiting for correlation evidence;
      `upsert_pbc_edge` mints them with an evidence id and, when it arrives for a
      pending (source, target), removes the provisional entry and upgrades it.

    claim_builder.rs: a claim on an evidence-free edge is forced to `Unproven`
      regardless of its confidence.

    evidence/retention.rs: only evidence cited by a claim is persisted.

So the captured evidence count is governed by how many provisional edges get
upgraded. This tool measures that ratio from a captured database: it counts the
PolicyBoundaryCrossing claims by state, which is the observable proxy for
"upgraded vs still-provisional".

Measured 2026-11-19 (`stealth-team-oncall-handoff`): the run that persisted 2,634
evidence rows had 13% `Unproven` claims; the runs that persisted none had 57-73%.
The threshold below marks a capture as evidence-starved when Unproven exceeds 40%.

This tool reports provenance only; it does not change the builder.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-edge-provenance/1"

# Above this share of Unproven claims, retention drops nearly all evidence.
EVIDENCE_STARVED_UNPROVEN_SHARE = 0.40


def provenance_report(db_path: Path) -> dict:
    db_path = Path(db_path)
    if not db_path.is_file():
        return {"schema": SCHEMA, "status": "NO_DATA", "db_path": str(db_path)}

    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        # Refuse partial snapshots: §123 saw the same capture report 0 then 5,341
        # evidence rows because finalize had not finished. `runs.ended_at_ns` is set
        # by the RunFinalVerdict handler after the batch commit.
        try:
            runs = conn.execute("SELECT run_id, ended_at_ns FROM runs").fetchall()
        except sqlite3.Error:
            return {
                "schema": SCHEMA,
                "status": "INCOMPLETE",
                "db_path": str(db_path),
                "reason": "runs_table_unavailable",
            }
        if not runs:
            return {
                "schema": SCHEMA,
                "status": "INCOMPLETE",
                "db_path": str(db_path),
                "reason": "no_run_row",
            }
        open_runs = [run_id for run_id, ended in runs if ended is None]
        if open_runs:
            return {
                "schema": SCHEMA,
                "status": "INCOMPLETE",
                "db_path": str(db_path),
                "reason": f"run_not_finalized:{open_runs[0]}",
                "note": (
                    "counts from a capture that has not finalized are still filling; "
                    "re-read after the collector exits"
                ),
            }
        states: dict[str, int] = {}
        try:
            for state, count in conn.execute(
                "SELECT claim_state, COUNT(*) FROM responsibility_claims GROUP BY claim_state"
            ):
                states[str(state)] = count
        except sqlite3.Error:
            return {"schema": SCHEMA, "status": "NO_DATA", "db_path": str(db_path)}

        total = sum(states.values())
        if not total:
            return {"schema": SCHEMA, "status": "NO_CLAIMS", "db_path": str(db_path)}

        unproven = states.get("Unproven", 0)
        confirmed = states.get("Confirmed", 0)
        share = unproven / total
        try:
            evidence_rows = conn.execute(
                "SELECT COUNT(*) FROM correlation_evidence"
            ).fetchone()[0]
        except sqlite3.Error:
            evidence_rows = 0

        starved = share > EVIDENCE_STARVED_UNPROVEN_SHARE
        return {
            "schema": SCHEMA,
            "status": "COMPUTED",
            "db_path": str(db_path),
            "claims": total,
            "claim_states": states,
            "unproven_share": round(share, 4),
            "confirmed_claims": confirmed,
            "correlation_evidence": evidence_rows,
            "evidence_starved": starved,
            "verdict": (
                "provisional_edges_outnumber_upgraded_ones"
                if starved
                else "enough_edges_upgraded_to_keep_evidence"
            ),
            "note": (
                "an edge minted by upsert_provisional_pbc carries no evidence and its "
                "claim is forced to Unproven; retention persists only evidence cited by "
                "a claim, so a high Unproven share means the capture keeps almost no "
                "evidence even though the collector observed the actions"
            ),
        }
    finally:
        conn.close()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = provenance_report(args.db)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "claims": report.get("claims"),
                "unproven_share": report.get("unproven_share"),
                "correlation_evidence": report.get("correlation_evidence"),
                "verdict": report.get("verdict"),
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
