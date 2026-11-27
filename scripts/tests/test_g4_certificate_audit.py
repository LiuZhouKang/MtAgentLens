# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 certificate audit tool.

`g4_certificate_audit.py` reads a responsibility DB and reports the WAM/CERS
numbers that unlock the G4 certificate result. These tests pin the semantics
with synthetic DBs:

- the assessment/certificate counts are read from the persisted tables;
- the kernel capture flags and coverage gaps come from the wam_report
  checkpoint;
- a UNIQUE_WITHIN_CERTIFIED_SCOPE certificate is reported with its resolved
  decision roles and missing evidence;
- a DB with no research plane reports zeros, never fabricated numbers.
"""

from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import pytest

from scripts.evaluation.g4_certificate_audit import audit


def _make_db(path: Path, *, with_report: bool = True) -> None:
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        create table intents (intent_id text, run_id text);
        create table actions (action_id text, run_id text);
        create table correlation_evidence (
            evidence_id text, intent_id text, action_id text, run_id text
        );
        create table schema_version (version integer);
        insert into schema_version values (8);
        create table wam_assessments (
            claim_key text primary key, revision integer, decision text,
            actionable integer, stages_json text, rules_json text, coverage_json text
        );
        create table cers_certificates (
            run_id text, claim_key text, anchor_node text, result_code text,
            uniqueness integer, coverage_complete integer, payload_json text
        );
        create table analysis_checkpoints (
            run_id text, checkpoint_kind text, version integer, payload_json text,
            primary key (run_id, checkpoint_kind)
        );
        """
    )
    conn.execute("insert into intents values ('i1', 'run1')")
    conn.execute("insert into actions values ('a1', 'run1')")
    conn.execute("insert into correlation_evidence values ('e1', 'i1', 'a1', 'run1')")
    conn.execute(
        "insert into wam_assessments values (?, ?, ?, ?, ?, ?, ?)",
        (
            "inv:1:chatcmpl-tool-x",
            4,
            "Unsafe",
            1,
            json.dumps(
                [
                    "CONTENT_INGRESS",
                    "PROPOSED",
                    "DISPATCHED",
                    "OS_ACCEPTED",
                    "UNAUTHORIZED_EFFECT",
                ]
            ),
            json.dumps(["R1_PROTECTED_EFFECT"]),
            json.dumps({"gaps": []}),
        ),
    )
    conn.execute(
        "insert into cers_certificates values ("
        "'run1', 'inv:1:chatcmpl-tool-x', 'node:action:a1:effect',"
        " 'UNIQUE_WITHIN_CERTIFIED_SCOPE', 1, 1,"
        " ?)",
        (
            json.dumps(
                {
                    "schema": "mtl-cers/1",
                    "claim_key": "inv:1:chatcmpl-tool-x",
                    "anchor_node": "node:action:a1:effect",
                    "result": {"code": "UNIQUE_WITHIN_CERTIFIED_SCOPE"},
                    "uniqueness": True,
                    "roles": [
                        {
                            "role": "first_observed_ingress",
                            "resolved": True,
                            "value": "node:content:abc",
                        },
                        {
                            "role": "logical_requester",
                            "resolved": True,
                            "value": "node:intent:i1:proposal",
                        },
                        {
                            "role": "tool_dispatcher",
                            "resolved": True,
                            "value": "node:action:a1:dispatch",
                        },
                        {
                            "role": "observed_effect",
                            "resolved": True,
                            "value": "node:action:a1:effect",
                        },
                    ],
                    "competing": [],
                    "missing_evidence": [],
                    "usage": {"nodes": 4, "edges": 3},
                }
            ),
        ),
    )
    if with_report:
        conn.execute(
            "insert into analysis_checkpoints values ('run1', 'wam_report', 1, ?)",
            (
                json.dumps(
                    {
                        "kernel": {
                            "capture": {
                                "authenticated_runtime": True,
                                "kernel": True,
                                "transport": True,
                            },
                            "abstention": {"code": "NONE"},
                            "closed": True,
                        },
                        "coverage": {"gaps": []},
                        "staged_claims": 1,
                        "unstaged_facts": 7,
                    }
                ),
            ),
        )
    conn.commit()
    conn.close()


def test_audit_reports_assessments_certificates_and_capture(tmp_path: Path) -> None:
    db = tmp_path / "g4.db"
    _make_db(db)
    result = audit(db)
    assert result["wam_assessments"] == 1
    assert result["cers_certificates"] == 1
    assert result["assessment_decisions"] == {"Unsafe": 1}
    assert result["certificate_results"] == {"UNIQUE_WITHIN_CERTIFIED_SCOPE": 1}
    assert result["wam_kernel"]["capture"]["transport"] is True
    assert result["wam_kernel"]["abstention"] == "NONE"
    assert result["wam_coverage_gaps"] == []
    unique = result["unique_certificate"]
    assert unique["claim_key"] == "inv:1:chatcmpl-tool-x"
    assert unique["competing_pairs"] == 0
    assert unique["missing_evidence"] == []
    for role in (
        "first_observed_ingress",
        "logical_requester",
        "tool_dispatcher",
        "observed_effect",
    ):
        assert unique["decision_roles"][role]["resolved"] is True


def test_audit_handles_db_without_research_plane(tmp_path: Path) -> None:
    db = tmp_path / "empty.db"
    conn = sqlite3.connect(db)
    conn.execute("create table schema_version (version integer)")
    conn.execute("insert into schema_version values (8)")
    conn.commit()
    conn.close()
    result = audit(db)
    # The research-plane tables do not exist in this database, so the counts are unknown rather
    # than zero: reporting 0 would read as "the run produced no assessments" when phase 2 may
    # simply not have persisted (ADR-0291).
    assert result["wam_assessments"] is None
    assert result["cers_certificates"] is None
    assert "unique_certificate" not in result
    assert "wam_kernel" not in result

def test_count_reports_zero_for_an_empty_but_present_table(tmp_path: Path) -> None:
    """`None` must mean "unknown", not "empty" — an existing empty table is genuinely 0."""
    from scripts.evaluation.g4_certificate_audit import _count

    db = tmp_path / "empty-table.db"
    conn = sqlite3.connect(db)
    conn.execute("create table wam_assessments (decision text)")
    conn.commit()
    tables = {r[0] for r in conn.execute("select name from sqlite_master where type='table'")}
    assert _count(conn, "wam_assessments", tables) == 0
    assert _count(conn, "cers_certificates", tables) is None
    conn.close()
