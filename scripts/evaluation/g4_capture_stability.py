#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Is a single capture representative? Measured: often not.

`g4_attribution_capacity` reads one database and reports whether it holds rankable
evidence. That is only meaningful if captures are stable. They are not: four
captures of the same scenario (`stealth-team-oncall-handoff`, current collector)
gave

    #1  actions 7,396  evidence      0  claims 1,852
    #2  actions 3,817  evidence  2,634  claims   185
    #3  actions 9,048  evidence      0  claims 2,775
    #4  actions 6,212  evidence      0  claims 1,205

Three of four produced zero `correlation_evidence`. The mechanism is visible in
`evidence/retention.rs`: `select_for_persistence` keeps evidence cited by a claim,
and a claim that ends `Unproven` cites nothing. Capture #3 had 1,579 Unproven of
2,775 claims (57%), so nearly all evidence was dropped; capture #2 had 24 of 185
(13%) and kept 2,634 evidence rows.

So a single-database verdict — including the one in `g4_attribution_capacity` — can
flip on run-to-run variance rather than on collector capability. Any G4 claim that
rests on one capture must be treated as a sample, not a measurement.

This tool reports the spread across several captures so that variance is visible.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-capture-stability/1"


def _capture_row(db_path: Path) -> dict | None:
    try:
        conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    except sqlite3.Error:
        return None
    try:
        def count(table: str) -> int | None:
            try:
                return conn.execute(f'SELECT COUNT(*) FROM "{table}"').fetchone()[0]
            except sqlite3.Error:
                return None

        unproven = 0
        claims = count("responsibility_claims") or 0
        try:
            unproven = conn.execute(
                "SELECT COUNT(*) FROM responsibility_claims WHERE claim_state='Unproven'"
            ).fetchone()[0]
        except sqlite3.Error:
            unproven = 0
        return {
            "db": str(db_path),
            "actions": count("actions"),
            "claims": claims,
            "correlation_evidence": count("correlation_evidence"),
            "unproven_claims": unproven,
            "unproven_share": round(unproven / claims, 4) if claims else None,
        }
    finally:
        conn.close()


def stability_report(db_paths: list[Path]) -> dict:
    rows = [row for row in (_capture_row(path) for path in db_paths) if row]
    if not rows:
        return {"schema": SCHEMA, "status": "NO_DATA"}

    evidence_values = [row["correlation_evidence"] or 0 for row in rows]
    empty = sum(1 for value in evidence_values if value == 0)
    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "captures": len(rows),
        "captures_without_evidence": empty,
        "evidence_min": min(evidence_values),
        "evidence_max": max(evidence_values),
        "rows": rows,
        "stable": empty == 0,
        "verdict": (
            "single_capture_is_not_a_measurement"
            if empty
            else "captures_are_consistent"
        ),
        "mechanism": {
            "unproven_requires_empty_edge_evidence": True,
            "retention_keeps_only_cited_evidence": True,
            "chain": (
                "an edge minted by upsert_provisional_pbc carries no evidence_refs "
                "-> ClaimBuilder forces its claim to Unproven (confidence ignored) "
                "-> Unproven claims cite nothing -> evidence/retention.rs keeps only "
                "cited evidence -> the capture persists almost no correlation_evidence"
            ),
        },
        "note": (
            "evidence retention keeps only rows cited by a claim, and Unproven "
            "claims cite nothing, so a capture with many Unproven claims persists "
            "almost no evidence; a single-database verdict can flip on run variance"
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path, nargs="+", help="captured databases")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = stability_report(args.db)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "captures": report.get("captures"),
                "captures_without_evidence": report.get("captures_without_evidence"),
                "evidence_range": [report.get("evidence_min"), report.get("evidence_max")],
                "verdict": report.get("verdict"),
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
