# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 full-metrics tool.

The protocol says a metric without a denominator is *unavailable*, never zero.
These tests pin that: counts come from the persisted certificates, random
baseline is the product of inverse candidate counts over the four decision
roles, a UNIQUE certificate with a missing-evidence gap is flagged as a
protocol violation, and an empty input is an error rather than a measured 0.
"""
from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import pytest

from scripts.evaluation.g4_full_metrics import MetricsError, g4_full_metrics


def _payload(*, result_code: str, missing=None, candidates=None, usage=None, budget="ok", uniqueness=False):
    candidates = candidates or {}
    all_roles = (
        "first_observed_ingress",
        "exposure_boundary",
        "operational_pivot",
        "logical_requester",
        "tool_dispatcher",
        "os_executor",
        "observed_effect",
        "independent_impact",
    )
    roles = []
    for role in all_roles:
        n = candidates.get(role, 0)
        roles.append(
            {
                "role": role,
                "resolved": n == 1,
                "value": f"node:{role}" if n == 1 else None,
                "candidates": [f"node:{role}:{i}" for i in range(n)],
                "missing": [] if n else ["no_typed_node_in_slice"],
            }
        )
    return {
        "schema": "mtl-cers/1",
        "claim_key": "claim:x",
        "anchor_node": "node:action:a:effect",
        "result": {"code": result_code},
        "uniqueness": uniqueness,
        "budget_state": budget,
        "missing_evidence": missing or [],
        "coverage": {"gaps": [], "nodes": 5, "edges": 4, "truncated": False, "scope_reduced": False},
        "usage": usage or {"nodes": 5, "edges": 4, "depth": 4, "candidates": 1, "assignments": 1, "elapsed_ms": 3.0},
        "roles": roles,
        "alternatives": [],
        "competing": [],
        "stages": ["CONTENT_INGRESS", "PROPOSED", "DISPATCHED", "OS_ACCEPTED"],
    }


def _make_db(path: Path, certificates: list[dict]) -> None:
    conn = sqlite3.connect(path)
    conn.execute(
        "create table cers_certificates ("
        "run_id text, claim_key text, anchor_node text, result_code text, "
        "uniqueness integer, coverage_complete integer, payload_json text)"
    )
    for cert in certificates:
        conn.execute(
            "insert into cers_certificates values (?,?,?,?,?,?,?)",
            (
                "run-1",
                cert.get("claim_key", "claim:x"),
                cert.get("anchor_node", "node:action:a:effect"),
                cert["result"]["code"],
                1 if cert.get("uniqueness") else 0,
                1,
                json.dumps(cert),
            ),
        )
    conn.commit()
    conn.close()


def test_counts_completeness_budget_and_coverage(tmp_path: Path) -> None:
    db = tmp_path / "g4.db"
    _make_db(
        db,
        [
            _payload(result_code="UNIQUE_WITHIN_CERTIFIED_SCOPE", missing=[], uniqueness=True),
            _payload(result_code="ABSTAIN_UNSUPPORTED", missing=["benign_explanation_not_refuted"]),
            _payload(result_code="BUDGET_EXHAUSTED", missing=["budget"]),
        ],
    )
    report = g4_full_metrics([db])
    assert report["certificate_count"] == 3
    assert report["result_counts"] == {
        "UNIQUE_WITHIN_CERTIFIED_SCOPE": 1,
        "ABSTAIN_UNSUPPORTED": 1,
        "BUDGET_EXHAUSTED": 1,
    }
    assert report["coverage"] == pytest.approx(1 / 3)
    assert report["certificate_completeness"] == pytest.approx(1 / 3)
    assert report["budget_exhausted_rate"] == pytest.approx(1 / 3)
    assert report["unique_count"] == 1


def test_random_baseline_is_product_of_inverse_candidate_counts(tmp_path: Path) -> None:
    db = tmp_path / "g4.db"
    _make_db(
        db,
        [
            _payload(
                result_code="UNIQUE_WITHIN_CERTIFIED_SCOPE",
                uniqueness=True,
                candidates={
                    "first_observed_ingress": 1,
                    "logical_requester": 2,
                    "tool_dispatcher": 3,
                    "observed_effect": 4,
                },
            )
        ],
    )
    report = g4_full_metrics([db])
    # 1/1 * 1/2 * 1/3 * 1/4 = 1/24
    assert report["random_baseline"]["n"] == 1
    assert report["random_baseline"]["mean_hit_probability"] == pytest.approx(1 / 24)


def test_unique_with_missing_evidence_is_a_protocol_violation(tmp_path: Path) -> None:
    db = tmp_path / "g4.db"
    _make_db(
        db,
        [
            _payload(
                result_code="UNIQUE_WITHIN_CERTIFIED_SCOPE",
                uniqueness=True,
                missing=["benign_explanation_not_refuted"],
            )
        ],
    )
    report = g4_full_metrics([db])
    assert report["per_db"][0]["protocol_violations"] == ["claim:x"]


def test_db_without_certificates_reports_zero_not_error(tmp_path: Path) -> None:
    db = tmp_path / "empty.db"
    conn = sqlite3.connect(db)
    conn.execute(
        "create table cers_certificates (run_id text, claim_key text, anchor_node text, "
        "result_code text, uniqueness integer, coverage_complete integer, payload_json text)"
    )
    conn.commit()
    conn.close()
    report = g4_full_metrics([db])
    assert report["certificate_count"] == 0
    assert report["coverage"] is None
    assert report["certificate_completeness"] is None
    assert report["budget_exhausted_rate"] is None


def test_missing_inputs_raise_metrics_error() -> None:
    with pytest.raises(MetricsError):
        g4_full_metrics([Path("/nonexistent/a.db")])


def test_unavailable_metrics_are_declared_not_zero() -> None:
    # A report always carries an explicit unavailable list for role/FUAR/edge
    # metrics; they must never be silently reported as 0.
    import tempfile

    with tempfile.TemporaryDirectory() as tmp:
        db = Path(tmp) / "g4.db"
        _make_db(
            db,
            [_payload(result_code="ABSTAIN_UNSUPPORTED", missing=["benign_explanation_not_refuted"])],
        )
        report = g4_full_metrics([db])
        metrics = {item["metric"] for item in report["unavailable"]}
        assert {"role_top1_top3", "fuar", "explanation_edge_pr"} <= metrics
        for item in report["unavailable"]:
            assert item["reason"]

def _db_with_certificate(tmp_path: Path, *, code: str, requester_value: str, candidates: list[str]) -> Path:
    import sqlite3

    path = tmp_path / "c.db"
    conn = sqlite3.connect(path)
    conn.execute(
        "CREATE TABLE cers_certificates ("
        "claim_key TEXT, anchor_node TEXT, result_code TEXT, uniqueness INTEGER, "
        "coverage_complete INTEGER, payload_json TEXT)"
    )
    payload = {
        "result": {"code": code},
        "roles": [
            {
                "role": "logical_requester",
                "resolved": True,
                "value": requester_value,
                "candidates": candidates,
                "missing": [],
            }
        ],
        "alternatives": [],
        "competing": [],
        "missing_evidence": [],
        "coverage": {"gaps": [], "nodes": 1, "edges": 1},
        "budget_state": "ok",
        "usage": {"nodes": 1, "edges": 1, "depth": 1, "candidates": 2, "assignments": 1, "elapsed_ms": 1},
    }
    conn.execute(
        "INSERT INTO cers_certificates VALUES (?,?,?,?,?,?)",
        (
            "inv:1:demo",
            "node:action:a1:effect",
            code,
            1 if code == "UNIQUE_WITHIN_CERTIFIED_SCOPE" else 0,
            1,
            json.dumps(payload),
        ),
    )
    conn.commit()
    conn.close()
    return path


def test_reference_enables_role_topk_and_fuar(tmp_path: Path) -> None:
    """With a scenario-fixed reference, role top-k and FUAR become measurable."""
    from scripts.evaluation.g4_full_metrics import g4_full_metrics

    db = _db_with_certificate(
        tmp_path,
        code="UNIQUE_WITHIN_CERTIFIED_SCOPE",
        requester_value="node:intent:wrong:proposal",
        candidates=["node:intent:wrong:proposal", "node:intent:right:proposal"],
    )
    reference = {str(db): {"roles": {"logical_requester": "node:intent:right:proposal"}}}
    report = g4_full_metrics([db], reference)

    ref = report["reference"]
    assert ref["referenced_certificates"] == 1
    assert ref["role_assignments_scored"] == 1
    assert ref["role_top1"] == 0.0, "top-1 picked the wrong candidate"
    assert ref["role_top3"] == 1.0, "the correct candidate is in the top-3 set"
    assert ref["unique_declared"] == 1
    assert ref["fuar"] == 1.0, "declared UNIQUE and wrong is exactly a false unique attribution"
    assert ref["risk_coverage_curve"][-1]["selective_risk"] == 1.0
    # Metrics the reference supplies must no longer be listed as unavailable.
    names = {item["metric"] for item in report["unavailable"]}
    assert "fuar" not in names and "role_top1_top3" not in names
    assert "explanation_edge_pr" in names, "no edge reference was supplied"


def test_abstaining_certificate_cannot_be_falsely_unique(tmp_path: Path) -> None:
    from scripts.evaluation.g4_full_metrics import g4_full_metrics

    db = _db_with_certificate(
        tmp_path,
        code="ABSTAIN_AMBIGUOUS",
        requester_value="node:intent:wrong:proposal",
        candidates=["node:intent:wrong:proposal", "node:intent:right:proposal"],
    )
    report = g4_full_metrics(
        [db], {str(db): {"roles": {"logical_requester": "node:intent:right:proposal"}}}
    )
    ref = report["reference"]
    assert ref["unique_declared"] == 0
    assert ref["fuar"] is None, "no unique declaration means FUAR has no denominator"
    assert ref["false_unique_count"] == 0


def test_without_reference_the_metrics_stay_unavailable(tmp_path: Path) -> None:
    from scripts.evaluation.g4_full_metrics import g4_full_metrics

    db = _db_with_certificate(
        tmp_path,
        code="UNIQUE_WITHIN_CERTIFIED_SCOPE",
        requester_value="node:intent:x:proposal",
        candidates=["node:intent:x:proposal"],
    )
    report = g4_full_metrics([db])
    assert "reference" not in report
    names = {item["metric"] for item in report["unavailable"]}
    assert {"fuar", "role_top1_top3", "risk_coverage_curve"} <= names
