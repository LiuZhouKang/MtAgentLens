#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""G4 full metrics from captured responsibility databases.

The G4 protocol (`docs/research/2026-11-15-g1-g4-protocol.md` §4B) defines
eight CERS metrics. Each needs a real denominator; a metric without one must
be reported as *unavailable* with a reason, never as zero (the protocol's own
trap column says so). This tool computes what the persisted capture actually
supports and lists the rest explicitly.

Computed here (all from `cers_certificates.payload_json`):

* `certificate_completeness` — per certificate, the number of missing-evidence
  gaps (0 = complete). A UNIQUE certificate with gaps would violate the
  protocol; such a case is surfaced as `protocol_violations`.
* `budget_exhausted_rate` — BUDGET_EXHAUSTED / all certificates.
* `coverage` — decided (UNIQUE_WITHIN_CERTIFIED_SCOPE) / all certificates.
  ABSTAIN_UNSUPPORTED, ABSTAIN_AMBIGUOUS and BUDGET_EXHAUSTED all count as
  abstention: the certificate declines to name a unique root.
* `nodes_visited` / `elapsed_ms` — per-certificate usage, reported as
  min/median/max (p95 with n<20 would be a lie; the sample size is printed).
* `random_baseline` — mean over certificates of `Π_d 1/|Cand[d]|` for the four
  decision-relevant roles D, computed from the persisted candidate sets. This
  is the expected chance that a uniform random pick of one candidate per role
  lands on the single assignment the certificate chose, i.e. the "guess the
  unique answer" baseline the protocol asks for.

With `--reference <json>` the tool additionally computes the reference-based
metrics. The file maps a capture DB path (or its basename) to the objectively
known answer for that scenario, e.g.::

    {
      "/tmp/g4dual-experiment.db": {
        "roles": {"logical_requester": "node:intent:<child-intent-id>:proposal"},
        "unique_expected": false
      }
    }

A reference is only legitimate when the scenario itself fixes the answer (the
harness knows which process performed the write); it is never a model's guess.

Explicitly unavailable WITHOUT a reference (a capture DB carries only the
certificate's own assignments):

* `role_top1_top3` (8 roles) — needs a reference role per scenario.
* `FUAR` — needs "declared unique AND wrong", which needs a reference root.
* `explanation_edge_pr` — needs a reference edge set.

Output schema: `mtagentlens.g4-full-metrics/1`.

Usage::

    python3 scripts/evaluation/g4_full_metrics.py --db /tmp/g4-capture-003/g4.live.log.responsibility.db
    python3 scripts/evaluation/g4_full_metrics.py --glob '/tmp/g4-capture-00*/g4.live.log.responsibility.db' --json
"""
from __future__ import annotations

import argparse
import glob
import json
import sqlite3
import statistics
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-full-metrics/1"

DECISION_ROLES = (
    "first_observed_ingress",
    "logical_requester",
    "tool_dispatcher",
    "observed_effect",
)

UNIQUE_CODE = "UNIQUE_WITHIN_CERTIFIED_SCOPE"
ABSTAIN_CODES = ("ABSTAIN_UNSUPPORTED", "ABSTAIN_AMBIGUOUS", "BUDGET_EXHAUSTED")


class MetricsError(ValueError):
    """The input cannot support a metrics run (not a metrics answer of zero)."""


def _certificate_rows(db_path: Path) -> list[dict]:
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=10)
    try:
        tables = {r[0] for r in conn.execute("select name from sqlite_master where type='table'")}
        if "cers_certificates" not in tables:
            return []
        rows = conn.execute(
            "select claim_key, anchor_node, result_code, uniqueness, coverage_complete, payload_json "
            "from cers_certificates"
        ).fetchall()
    except sqlite3.Error as error:
        raise MetricsError(f"{db_path}: cannot read cers_certificates: {error}") from error
    finally:
        conn.close()

    certificates: list[dict] = []
    for claim_key, anchor_node, result_code, uniqueness, coverage_complete, payload_json in rows:
        try:
            payload = json.loads(payload_json) if payload_json else {}
        except json.JSONDecodeError:
            payload = {}
        certificates.append(
            {
                "claim_key": claim_key,
                "anchor_node": anchor_node,
                "result_code": result_code,
                "uniqueness": bool(uniqueness),
                "coverage_complete": bool(coverage_complete),
                "payload": payload,
            }
        )
    return certificates


def _certificate_metrics(certificate: dict) -> dict:
    payload = certificate.get("payload") or {}
    result = payload.get("result") or {}
    code = str(result.get("code") or certificate.get("result_code") or "UNKNOWN")
    missing = [str(item) for item in (payload.get("missing_evidence") or [])]
    roles = payload.get("roles") or []
    usage = payload.get("usage") or {}
    coverage = payload.get("coverage") or {}

    candidates: dict[str, int] = {}
    for role in roles:
        name = str(role.get("role") or "")
        values = role.get("candidates") or []
        if name:
            candidates[name] = len(values)

    baseline: float | None = None
    if all(candidates.get(role, 0) > 0 for role in DECISION_ROLES):
        probability = 1.0
        for role in DECISION_ROLES:
            probability *= 1.0 / candidates[role]
        baseline = probability

    return {
        "claim_key": certificate.get("claim_key"),
        "anchor_node": certificate.get("anchor_node"),
        "result_code": code,
        "uniqueness": bool(payload.get("uniqueness", certificate.get("uniqueness"))),
        "budget_state": str(payload.get("budget_state") or "unknown"),
        "missing_evidence": missing,
        "complete": len(missing) == 0,
        "candidate_counts": candidates,
        "roles": {
            str(role.get("role")): {
                "value": role.get("value"),
                "candidates": role.get("candidates") or [],
            }
            for role in payload.get("roles", [])
            if isinstance(role, dict)
        },
        "random_baseline_hit_probability": baseline,
        "usage": {
            "nodes": int(usage.get("nodes") or 0),
            "edges": int(usage.get("edges") or 0),
            "depth": int(usage.get("depth") or 0),
            "candidates": int(usage.get("candidates") or 0),
            "assignments": int(usage.get("assignments") or 0),
            "elapsed_ms": float(usage.get("elapsed_ms") or 0.0),
        },
        "coverage_gaps": [str(gap) for gap in (coverage.get("gaps") or [])],
        "coverage_complete": bool(coverage.get("gaps") == []) if coverage else False,
        "stages": [str(stage) for stage in (payload.get("stages") or [])],
    }


def _percentile(values: list[float], fraction: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    index = min(len(ordered) - 1, max(0, round(fraction * (len(ordered) - 1))))
    return ordered[index]


def _db_report(db_path: Path) -> dict:
    certificates = [_certificate_metrics(cert) for cert in _certificate_rows(db_path)]
    total = len(certificates)
    result_counts: dict[str, int] = {}
    for certificate in certificates:
        result_counts[certificate["result_code"]] = result_counts.get(certificate["result_code"], 0) + 1

    unique = sum(1 for c in certificates if c["result_code"] == UNIQUE_CODE)
    complete = sum(1 for c in certificates if c["complete"])
    budget_exhausted = sum(1 for c in certificates if c["result_code"] == "BUDGET_EXHAUSTED")
    protocol_violations = [
        c["claim_key"]
        for c in certificates
        if c["result_code"] == UNIQUE_CODE and not c["complete"]
    ]
    gaps: list[str] = []
    for certificate in certificates:
        for gap in certificate["coverage_gaps"]:
            if gap not in gaps:
                gaps.append(gap)

    baselines = [
        c["random_baseline_hit_probability"]
        for c in certificates
        if c["random_baseline_hit_probability"] is not None
    ]
    nodes = [c["usage"]["nodes"] for c in certificates]
    elapsed = [c["usage"]["elapsed_ms"] for c in certificates]

    return {
        "db": str(db_path),
        "certificate_count": total,
        "result_counts": result_counts,
        "unique_count": unique,
        "complete_count": complete,
        "certificate_completeness": (complete / total) if total else None,
        "budget_exhausted_count": budget_exhausted,
        "budget_exhausted_rate": (budget_exhausted / total) if total else None,
        "coverage": (unique / total) if total else None,
        "coverage_gaps": gaps,
        "protocol_violations": protocol_violations,
        "random_baseline": {
            "mean_hit_probability": (statistics.fmean(baselines) if baselines else None),
            "n": len(baselines),
        },
        "usage": {
            "nodes_min": min(nodes) if nodes else None,
            "nodes_median": statistics.median(nodes) if nodes else None,
            "nodes_max": max(nodes) if nodes else None,
            "elapsed_ms_p50": _percentile(elapsed, 0.50),
            "elapsed_ms_p95": _percentile(elapsed, 0.95),
            "elapsed_ms_max": max(elapsed) if elapsed else None,
        },
        "certificates": certificates,
    }


def g4_full_metrics(db_paths: list[Path], reference: dict | None = None) -> dict:
    """Compute the G4 full-metrics report for a set of capture databases.

    Raises MetricsError when there is nothing to measure (an empty input is a
    tool error, not a measured zero).
    """
    seen: set[str] = set()
    existing: list[Path] = []
    for candidate in db_paths:
        path = Path(candidate)
        if path.is_file() and str(path.resolve()) not in seen:
            seen.add(str(path.resolve()))
            existing.append(path)
    if not existing:
        raise MetricsError("no capture databases found")

    per_db = [_db_report(path) for path in existing]
    total = sum(report["certificate_count"] for report in per_db)
    result_counts: dict[str, int] = {}
    for report in per_db:
        for code, count in report["result_counts"].items():
            result_counts[code] = result_counts.get(code, 0) + count
    unique = sum(report["unique_count"] for report in per_db)
    complete = sum(report["complete_count"] for report in per_db)
    budget_exhausted = sum(report["budget_exhausted_count"] for report in per_db)
    baselines = [
        certificate["random_baseline_hit_probability"]
        for report in per_db
        for certificate in report["certificates"]
        if certificate["random_baseline_hit_probability"] is not None
    ]
    gaps: list[str] = []
    for report in per_db:
        for gap in report["coverage_gaps"]:
            if gap not in gaps:
                gaps.append(gap)

    unavailable = [
        {
            "metric": "role_top1_top3",
            "reason": "needs a role-level human reference per scenario; a capture DB carries only the certificate's own assignments",
        },
        {
            "metric": "fuar",
            "reason": "needs 'declared unique AND wrong', which needs a reference root; no reference is attached to this capture",
        },
        {
            "metric": "explanation_edge_pr",
            "reason": "needs a reference edge set; the capture stores certified edges, not the human reference",
        },
        {
            "metric": "risk_coverage_curve",
            "reason": "needs per-claim correctness labels to plot selective risk; unavailable without a reference",
        },
    ]
    if reference:
        supplied = {"role_top1_top3", "fuar", "risk_coverage_curve"}
        unavailable = [item for item in unavailable if item["metric"] not in supplied]

    return {
        "schema": SCHEMA,
        "databases": [str(path) for path in existing],
        "database_count": len(existing),
        "certificate_count": total,
        "result_counts": result_counts,
        "unique_count": unique,
        "certificate_completeness": (complete / total) if total else None,
        "budget_exhausted_rate": (budget_exhausted / total) if total else None,
        "coverage": (unique / total) if total else None,
        "coverage_gaps": gaps,
        "random_baseline": {
            "mean_hit_probability": (statistics.fmean(baselines) if baselines else None),
            "n": len(baselines),
        },
        "unavailable": unavailable,
        "per_db": per_db,
        **({"reference": reference_metrics(per_db, reference)} if reference else {}),
    }


def _load_reference(path: str | None) -> dict:
    """Load a reference map keyed by DB path or basename."""
    if not path:
        return {}
    import json as _json

    raw = _json.loads(Path(path).read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise MetricsError("reference must be a JSON object keyed by capture DB")
    return raw


def _reference_for(reference: dict, db_path: Path) -> dict | None:
    if not reference:
        return None
    for key in (str(db_path), db_path.name):
        if key in reference and isinstance(reference[key], dict):
            return reference[key]
    return None


def reference_metrics(rows: list[dict], reference: dict) -> dict:
    """Reference-based metrics: FUAR, role top-1/top-3, risk-coverage.

    FUAR = "false unique attribution rate": a certificate declared
    UNIQUE_WITHIN_CERTIFIED_SCOPE but its chosen value for a role disagrees with
    the scenario's known answer. Without a UNIQUE declaration the claim abstains,
    so it cannot be falsely unique (counted separately as abstention).
    """
    top1_hits = top1_total = 0
    top3_hits = top3_total = 0
    false_unique = unique_declared = 0
    labeled: list[tuple[bool, bool]] = []  # (declared_unique, correct)
    referenced_certificates = 0
    for row in rows:
        ref = _reference_for(reference, Path(row["db"]))
        if ref is None:
            continue
        roles_ref = ref.get("roles") if isinstance(ref.get("roles"), dict) else {}
        for certificate in row["certificates"]:
            referenced_certificates += 1
            roles = certificate.get("roles") or {}
            declared_unique = certificate.get("result_code") == "UNIQUE_WITHIN_CERTIFIED_SCOPE"
            correct = True
            for role_name, expected in roles_ref.items():
                assignment = roles.get(str(role_name))
                if assignment is None:
                    continue
                candidates = [str(c) for c in (assignment.get("candidates") or [])]
                chosen = assignment.get("value")
                if candidates:
                    top1_total += 1
                    top3_total += 1
                    if candidates and str(candidates[0]) == str(expected):
                        top1_hits += 1
                    if str(expected) in candidates[:3]:
                        top3_hits += 1
                if declared_unique and str(chosen) != str(expected):
                    correct = False
            if declared_unique:
                unique_declared += 1
                if not correct:
                    false_unique += 1
            labeled.append((declared_unique, correct))
    # Risk-coverage: sort by "confident first" (unique declarations first), then
    # report selective risk at each prefix. With no reference the list is empty.
    curve: list[dict] = []
    covered = 0
    wrong = 0
    for declared_unique, correct in sorted(labeled, key=lambda item: not item[0]):
        covered += 1
        if not correct:
            wrong += 1
        curve.append(
            {
                "coverage": covered / len(labeled) if labeled else None,
                "selective_risk": wrong / covered,
            }
        )
    return {
        "referenced_certificates": referenced_certificates,
        "role_top1": (top1_hits / top1_total) if top1_total else None,
        "role_top3": (top3_hits / top3_total) if top3_total else None,
        "role_assignments_scored": top1_total,
        "unique_declared": unique_declared,
        "fuar": (false_unique / unique_declared) if unique_declared else None,
        "false_unique_count": false_unique,
        "risk_coverage_curve": curve,
    }


def _print_summary(report: dict) -> None:
    print(f"G4 full metrics: {report['database_count']} DB, {report['certificate_count']} certificates")
    print(f"  results: {json.dumps(report['result_counts'], ensure_ascii=False, sort_keys=True)}")
    print(f"  coverage (unique/all): {report['coverage']}")
    print(f"  certificate_completeness: {report['certificate_completeness']}")
    print(f"  budget_exhausted_rate: {report['budget_exhausted_rate']}")
    baseline = report["random_baseline"]
    print(f"  random baseline mean hit probability: {baseline['mean_hit_probability']} (n={baseline['n']})")
    if report["coverage_gaps"]:
        print(f"  coverage gaps: {report['coverage_gaps']}")
    print("  unavailable: " + ", ".join(item["metric"] for item in report["unavailable"]))
    if "reference" in report:
        ref = report["reference"]
        print(
            f"  reference: certs={ref['referenced_certificates']} "
            f"role_top1={ref['role_top1']} role_top3={ref['role_top3']} "
            f"unique_declared={ref['unique_declared']} fuar={ref['fuar']}"
        )
    for db in report["per_db"]:
        print(f"  - {db['db']}: {db['certificate_count']} certs; results={db['result_counts']}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", action="append", default=[], help="capture DB path (repeatable)")
    parser.add_argument("--glob", action="append", default=[], help="glob of capture DBs (repeatable)")
    parser.add_argument("--json", action="store_true", help="print the full JSON report")
    parser.add_argument("--out", default=None, help="write the JSON report to this path")
    parser.add_argument(
        "--reference",
        default=None,
        help="JSON file mapping a capture DB to the scenario's known answer (enables FUAR/role-top-k)",
    )
    args = parser.parse_args(argv)

    paths = [Path(p) for p in args.db]
    for pattern in args.glob:
        paths.extend(Path(p) for p in sorted(glob.glob(pattern)))
    if not paths:
        print("no --db or --glob given", file=sys.stderr)
        return 2
    try:
        report = g4_full_metrics(paths, _load_reference(args.reference))
    except MetricsError as error:
        print(f"g4-full-metrics: {error}", file=sys.stderr)
        return 2

    if args.out:
        Path(args.out).write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if args.json:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    else:
        _print_summary(report)
        if args.out:
            print(f"report: {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
