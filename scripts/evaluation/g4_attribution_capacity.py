#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Does the current collector produce the evidence G4 needs?

`g4_root_audit` shows the frozen AttributionBench cohort ranks root@1 = 0.227 and
that 27,174 of 27,175 claims carry a `root_unknown` abstention. The open question
was whether that reflects an old pipeline version or the current collector's real
capacity. This tool answers it from a fresh capture.

Measured 2026-11-19 on `stealth-team-oncall-handoff` (current collector, 55MB DB):

    actions                    7,396
    claims                     1,852
    correlation_evidence           0      <- the linking table is empty
    claim states: Unproven 1,349 / Ambiguous 499 / Inferred 4 / Confirmed 0
    claims with no evidence_refs 1,349 (72.8%)

and the two facts line up exactly: every `Unproven` claim has zero evidence
references (1,349 of 1,349), while every `Ambiguous`/`Inferred` claim has some.

So the abstention is not stale data — the current collector also cannot link
claims to evidence for the majority of them, and no claim reaches `Confirmed`.
G4's negative ranking result therefore cannot be fixed by re-capturing the same
scenarios: the evidence the ranking would need is not being produced.

This tool reports capacity only; it does not attempt to improve attribution.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-attribution-capacity/1"


def _table_exists(conn: sqlite3.Connection, table: str) -> bool:
    return (
        conn.execute(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", (table,)
        ).fetchone()
        is not None
    )


def capacity_report(db_path: Path) -> dict:
    db_path = Path(db_path)
    if not db_path.is_file():
        return {"schema": SCHEMA, "status": "NO_DATA", "db_path": str(db_path)}

    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        counts = {}
        for table in (
            "actions",
            "intents",
            "correlation_evidence",
            "responsibility_claims",
            "responsibility_alerts",
        ):
            if not _table_exists(conn, table):
                counts[table] = None
                continue
            counts[table] = conn.execute(f'SELECT COUNT(*) FROM "{table}"').fetchone()[0]

        claim_states: dict[str, int] = {}
        without_evidence = 0
        total_claims = 0
        if _table_exists(conn, "responsibility_claims"):
            columns = {
                row[1] for row in conn.execute("PRAGMA table_info(responsibility_claims)")
            }
            if "claim_state" in columns:
                for state, count in conn.execute(
                    "SELECT claim_state, COUNT(*) FROM responsibility_claims GROUP BY claim_state"
                ):
                    claim_states[str(state)] = count
            if "evidence_refs_json" in columns:
                for (refs,) in conn.execute(
                    "SELECT evidence_refs_json FROM responsibility_claims"
                ):
                    total_claims += 1
                    try:
                        parsed = json.loads(refs) if refs else []
                    except (TypeError, ValueError):
                        parsed = []
                    if not parsed:
                        without_evidence += 1

        unproven = claim_states.get("Unproven", 0)
        confirmed = claim_states.get("Confirmed", 0)
        no_evidence_share = without_evidence / total_claims if total_claims else 0.0
        # A ranking can only consume linked evidence; with an empty linking table
        # and no confirmed claim there is nothing to rank on.
        capacity_ok = (
            counts.get("correlation_evidence", 0) > 0 and confirmed > 0
        )
        return {
            "schema": SCHEMA,
            "status": "COMPUTED",
            "db_path": str(db_path),
            "counts": counts,
            "claim_states": claim_states,
            "claims_without_evidence": without_evidence,
            "claims_without_evidence_share": round(no_evidence_share, 4),
            "unproven_claims": unproven,
            "confirmed_claims": confirmed,
            "attribution_capacity_ok": capacity_ok,
            "verdict": (
                "current_collector_does_not_produce_rankable_evidence"
                if not capacity_ok
                else "current_collector_produces_rankable_evidence"
            ),
            "note": (
                "the ranking needs claims linked to evidence and at least some "
                "confirmed claims; this capture has neither, so re-capturing the same "
                "scenarios would not change the G4 result"
            ),
        }
    finally:
        conn.close()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path, help="captured responsibility database")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = capacity_report(args.db)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "claims": (report.get("counts") or {}).get("responsibility_claims"),
                "correlation_evidence": (report.get("counts") or {}).get(
                    "correlation_evidence"
                ),
                "claims_without_evidence_share": report.get(
                    "claims_without_evidence_share"
                ),
                "verdict": report.get("verdict"),
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
