#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Dangling evidence references: claims cite ids that the database never stored.

§114 measured a capture with 111 claims, 109 of them carrying `evidence_refs`, and an
empty `correlation_evidence` table. That is not "retention dropped the rows" — the
claims referenced ids that were never written, so the database is internally
inconsistent.

Root cause (§115): `routing.rs:610` only runs the correlator when the action has an
agent subject —

    if has_agent {
        let evidence_list = evidence_correlator.on_action(action, &snapshot);
        for ev in evidence_list { buffer.push_evidence(ev); }
    }

while claims are still built from the intent-level path. So a run where actions lack
agent ancestry produces claims whose evidence ids have no backing rows.

This tool measures the inconsistency so it cannot be mistaken for a retention effect.
It reads only; it does not attempt repair.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-evidence-integrity/1"


def capture_is_complete(conn: sqlite3.Connection) -> tuple[bool, str]:
    """Whether the run reached finalize, i.e. whether this snapshot is trustworthy.

    Reading a live database yields an incomplete picture: §123 saw
    `correlation_evidence` read as 0 and then 5,341 for the same capture a few
    minutes later, purely because finalize had not finished. Every count taken from
    a partial snapshot is meaningless, and several earlier conclusions in this
    investigation were built on exactly such readings.

    `runs.ended_at_ns` is written by the `RunFinalVerdict` handler after the pending
    batch is committed, so a non-NULL value means the run's rows are in place.
    """
    try:
        rows = conn.execute(
            "SELECT run_id, ended_at_ns FROM runs"
        ).fetchall()
    except sqlite3.Error:
        return False, "runs_table_unavailable"
    if not rows:
        return False, "no_run_row"
    open_runs = [run_id for run_id, ended in rows if ended is None]
    if open_runs:
        return False, f"run_not_finalized:{open_runs[0]}"
    return True, "finalized"


def integrity_report(db_path: Path) -> dict:
    db_path = Path(db_path)
    if not db_path.is_file():
        return {"schema": SCHEMA, "status": "NO_DATA", "db_path": str(db_path)}

    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        complete, completeness_reason = capture_is_complete(conn)
        if not complete:
            # Refuse to report counts from a snapshot that may still be filling.
            return {
                "schema": SCHEMA,
                "status": "INCOMPLETE",
                "db_path": str(db_path),
                "reason": completeness_reason,
                "note": (
                    "the run has not reached finalize, so counts from this snapshot are "
                    "not trustworthy; re-read after the collector exits (see §123, where "
                    "the same capture reported 0 then 5,341 correlation_evidence rows)"
                ),
            }
        tables = {
            row[0]
            for row in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")
        }
        if "responsibility_claims" not in tables:
            return {"schema": SCHEMA, "status": "NO_DATA", "db_path": str(db_path)}

        cited: set[str] = set()
        claims_with_refs = 0
        claims_total = 0
        # Per-claim refs are needed to answer "what would option A cost?" — A removes
        # the refs the write site would refuse, so a claim whose refs are *all*
        # refused becomes Unproven (claim_builder.rs:183 forces that state on an
        # empty ref list). Without this, choosing between options is guesswork.
        refs_per_claim: list[list[str]] = []
        for (raw,) in conn.execute(
            "SELECT evidence_refs_json FROM responsibility_claims"
        ):
            claims_total += 1
            try:
                refs = json.loads(raw) if raw else []
            except (TypeError, ValueError):
                refs = []
            refs = [str(ref) for ref in refs]
            refs_per_claim.append(refs)
            if refs:
                claims_with_refs += 1
                cited.update(refs)

        # Evidence reaches SQLite through two tables. `correlation_evidence` holds
        # rows written during the streaming pass; `evidence_refinements` holds the
        # phase-2 links whose `phase2_evidence_id` is what claims actually cite.
        # Reading only the first table made a healthy capture look entirely dangling
        # (§116: `atlas-recon-discovery` had 5,168 refinements and 0 correlation rows,
        # so the checker reported 5,322 dangling ids that were in fact stored).
        stored: set[str] = set()
        if "correlation_evidence" in tables:
            columns = {
                row[1] for row in conn.execute("PRAGMA table_info(correlation_evidence)")
            }
            id_column = "evidence_id" if "evidence_id" in columns else None
            if id_column:
                stored |= {
                    str(row[0])
                    for row in conn.execute(
                        f'SELECT "{id_column}" FROM correlation_evidence'
                    )
                }
        refinement_stored = 0
        if "evidence_refinements" in tables:
            columns = {
                row[1] for row in conn.execute("PRAGMA table_info(evidence_refinements)")
            }
            if "phase2_evidence_id" in columns:
                for (value,) in conn.execute(
                    "SELECT phase2_evidence_id FROM evidence_refinements "
                    "WHERE phase2_evidence_id IS NOT NULL"
                ):
                    stored.add(str(value))
                    refinement_stored += 1
            if "phase1_evidence_id" in columns:
                for (value,) in conn.execute(
                    "SELECT phase1_evidence_id FROM evidence_refinements "
                    "WHERE phase1_evidence_id IS NOT NULL"
                ):
                    stored.add(str(value))

        dangling = cited - stored
        # Option A (§ADR-0033): drop refs the write site refused. A claim left with
        # no refs is forced to Unproven, so this counts that population.
        claims_losing_all_refs = sum(
            1 for refs in refs_per_claim if refs and not (set(refs) & stored)
        )
        claims_keeping_some_refs = sum(
            1 for refs in refs_per_claim if refs and (set(refs) & stored)
        )
        return {
            "schema": SCHEMA,
            "status": "COMPUTED",
            "db_path": str(db_path),
            "capture_complete": True,
            "claims_total": claims_total,
            "claims_with_evidence_refs": claims_with_refs,
            "cited_evidence_ids": len(cited),
            "stored_evidence_rows": len(stored),
            "stored_refinement_rows": refinement_stored,
            "dangling_evidence_ids": len(dangling),
            "dangling_share": round(len(dangling) / len(cited), 4) if cited else 0.0,
            "consistent": not dangling,
            "option_a_impact": {
                "claims_losing_all_refs": claims_losing_all_refs,
                "claims_keeping_some_refs": claims_keeping_some_refs,
                "share_becoming_unproven": (
                    round(claims_losing_all_refs / claims_with_refs, 4)
                    if claims_with_refs
                    else 0.0
                ),
                "note": (
                    "option A removes refs the write site refused; a claim left with "
                    "none is forced to Unproven by claim_builder.rs:183, so this share "
                    "is the cost of choosing A"
                ),
            },
            "verdict": (
                "claims_cite_evidence_the_database_never_stored"
                if dangling
                else "evidence_references_resolve"
            ),
            "note": (
                "prune_persisted_ids() clears the parent-id sets wholesale, after which "
                "the write gate at runtime.rs:4045 refuses every evidence row while "
                "claims already hold their refs; this is an integrity gap, not retention"
            ),
        }
    finally:
        conn.close()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path, nargs="+")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    reports = [integrity_report(path) for path in args.db]
    if len(reports) == 1:
        report = reports[0]
    else:
        computed = [r for r in reports if r["status"] == "COMPUTED"]
        report = {
            "schema": SCHEMA,
            "status": "COMPUTED" if computed else "NO_DATA",
            "databases": len(reports),
            "inconsistent": sum(1 for r in computed if not r["consistent"]),
            "dangling_total": sum(r["dangling_evidence_ids"] for r in computed),
            "reports": reports,
        }
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "cited": report.get("cited_evidence_ids"),
                "stored": report.get("stored_evidence_rows"),
                "dangling": report.get("dangling_evidence_ids"),
                "verdict": report.get("verdict"),
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
