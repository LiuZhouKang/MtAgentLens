#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Audit a live G4 capture's WAM/CERS output.

Reads the responsibility database produced by `g4_live_capture.py` (or any
record/trace run with the research plane enabled) and reports the numbers that
unlock the G4 certificate result:

* `wam_assessments` count + decision/actionable breakdown + stage sets;
* `cers_certificates` count + result-code breakdown;
* the transport/authority capture flags the kernel froze at close;
* — when a UNIQUE_WITHIN_CERTIFIED_SCOPE certificate exists — the resolved
  decision-relevant roles and the missing-evidence list, so the certificate
  can be audited rather than just counted.

The audit is honest-first: it prints the raw persisted rows, never a claim
about them. PASS requires at least one assessment, at least one certificate,
and transport capture observed; the certificate distribution is reported but
not gated (an ABSTAIN_UNSUPPORTED certificate is a legitimate research
outcome for the read claims whose authority rule only forbids writes).

Usage:
    python3 scripts/evaluation/g4_certificate_audit.py \
        --db /tmp/g4-capture-002/g4.live.log.responsibility.db
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

SCHEMA = "mtagentlens.g4-certificate-audit/1"

CERT_RESULT_ORDER = (
    "UNIQUE_WITHIN_CERTIFIED_SCOPE",
    "ABSTAIN_AMBIGUOUS",
    "ABSTAIN_UNSUPPORTED",
    "BUDGET_EXHAUSTED",
)


def _count(conn: sqlite3.Connection, table: str, tables: set[str]) -> int | None:
    """Row count for `table`, or `None` when the table does not exist.

    A missing table is not an empty one: a capture whose phase 2 never persisted has no
    `wam_assessments` at all, and reporting 0 there reads as "the run produced no assessments"
    (ADR-0291). The caller already lists the tables, so the distinction is free.
    """
    if table not in tables:
        return None
    try:
        return conn.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
    except sqlite3.OperationalError:
        return None


def audit(db_path: Path) -> dict:
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    tables = {r[0] for r in conn.execute("select name from sqlite_master where type='table'")}
    out: dict = {
        "schema": SCHEMA,
        "db": str(db_path),
        "intents": _count(conn, "intents", tables),
        "actions": _count(conn, "actions", tables),
        "correlation_evidence": _count(conn, "correlation_evidence", tables),
        "wam_assessments": _count(conn, "wam_assessments", tables),
        "cers_certificates": _count(conn, "cers_certificates", tables),
    }

    if "wam_assessments" in tables:
        out["assessment_decisions"] = {
            decision: count
            for decision, count in conn.execute(
                "select decision, count(*) from wam_assessments group by decision"
            )
        }
        out["staged_claims"] = _count(conn, "wam_assessments", tables)
        stage_rows = conn.execute(
            "select stages_json from wam_assessments"
        ).fetchall()
        stage_sets = {}
        for (stages_json,) in stage_rows:
            try:
                stages = json.loads(stages_json)
            except json.JSONDecodeError:
                continue
            key = "+".join(sorted(stages))
            stage_sets[key] = stage_sets.get(key, 0) + 1
        out["stage_sets"] = stage_sets

    if "cers_certificates" in tables:
        cert_rows = conn.execute(
            "select result_code, count(*) from cers_certificates group by result_code"
        ).fetchall()
        out["certificate_results"] = dict(cert_rows)
        unique = conn.execute(
            "select payload_json from cers_certificates "
            "where result_code='UNIQUE_WITHIN_CERTIFIED_SCOPE'"
        ).fetchall()
        if unique:
            payload = json.loads(unique[0][0])
            roles = {
                r.get("role"): {
                    "resolved": r.get("resolved"),
                    "value": r.get("value"),
                }
                for r in payload.get("roles", [])
            }
            out["unique_certificate"] = {
                "claim_key": payload.get("claim_key"),
                "anchor_node": payload.get("anchor_node"),
                "decision_roles": {
                    role: roles.get(role)
                    for role in (
                        "first_observed_ingress",
                        "logical_requester",
                        "tool_dispatcher",
                        "observed_effect",
                    )
                },
                "missing_evidence": payload.get("missing_evidence"),
                "competing_pairs": len(payload.get("competing", [])),
                "usage": payload.get("usage"),
            }

    if "analysis_checkpoints" in tables:
        rows = conn.execute(
            "select payload_json from analysis_checkpoints where checkpoint_kind='wam_report'"
        ).fetchall()
        if rows:
            report = json.loads(rows[0][0])
            kernel = report.get("kernel", {})
            out["wam_kernel"] = {
                "capture": kernel.get("capture"),
                "abstention": kernel.get("abstention", {}).get("code"),
                "closed": kernel.get("closed"),
            }
            out["wam_coverage_gaps"] = report.get("coverage", {}).get("gaps", [])
            out["wam_staged_claims"] = report.get("staged_claims")
            out["wam_unstaged_facts"] = report.get("unstaged_facts")

    conn.close()
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--db", required=True)
    args = ap.parse_args()

    db_path = Path(args.db)
    if not db_path.exists():
        print(f"FAIL: db missing: {db_path}", file=sys.stderr)
        return 2
    result = audit(db_path)
    print(json.dumps(result, indent=2, ensure_ascii=False))

    ok = bool(
        result.get("wam_assessments")
        and result.get("cers_certificates")
        and result.get("wam_kernel", {}).get("capture", {}).get("transport")
    )
    print(
        "PASS (assessments + certificates + transport)"
        if ok
        else "PARTIAL (see numbers above)"
    )
    return 0 if ok else 3


if __name__ == "__main__":
    raise SystemExit(main())