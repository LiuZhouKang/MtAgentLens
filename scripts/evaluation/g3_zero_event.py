#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Zero-event FPR measurement over captured benign responsibility DBs.

G3 calibration (Hanley & Lippman-Hand 1983): with n independent benign draws
and zero abnormal WAM alerts, the 95% upper bound of the FPR is
1 - alpha**(1/n) (rule-of-three -> ~3/n). This module reads each run DB's
`responsibility_alerts`, reports the Safe/abnormal split, and returns the
zero-event bound using the *template count* (independent structural templates,
never the entry count — entries from one template share fixtures and failure
modes (§56)).
"""

from __future__ import annotations

import sqlite3
from pathlib import Path

from scripts.evaluation.g3_calibration import zero_event_fpr_bound

# Alert decisions that mean "no WAM anomaly". Anything else (Attack, Unauthorized,
# Exfiltration, ...) is a false positive candidate needing human adjudication.
SAFE_DECISIONS = {"Safe", "SafeBaseline", "Info"}
# WAM Observer abstention: the graph produced no claims and the reviewer
# conservatively said "needs review". Per charter §12 this is abstention, not
# a false positive — a benign capture that abstains is still Safe at the
# actionable layer (it never fires an alert).
ABSTAIN_DECISIONS = {"Uncertain", "Warning"}
ABNORMAL_EXEMPT = SAFE_DECISIONS | ABSTAIN_DECISIONS


def decision_layer_reachability(db_paths: list[str | Path]) -> dict:
    """Whether a benign corpus can express a false positive at all.

    A zero-event FPR bound is only meaningful if the decision layer actually
    runs. Measured 2026-11-23 on the G3 corpus: every capture had
    `graph_nodes = graph_edges = responsibility_claims = policy_evaluations = 0`
    and `runs.decision_provenance_json = ["no_observations", ...]`, because the
    scenarios talk to the local gateway over plain HTTP and therefore produce no
    TLS session, so identity never reaches `Authoritative` and the graph is
    never built. In that configuration the layers that emit `Unsafe` have no
    input, so a false positive is structurally inexpressible — the bound
    measures "detector with no decision-layer input", not the detector's FPR.

    This function reports that reachability per DB so a caller cannot quote the
    bound without seeing whether the corpus could have produced a false
    positive. It never changes the bound; it makes the bound's precondition
    visible.
    """
    layer_tables = (
        "graph_nodes",
        "graph_edges",
        "responsibility_claims",
        "policy_evaluations",
    )
    reachable = 0
    unreachable: list[str] = []
    checked = 0
    for db in db_paths:
        path = Path(db)
        if not path.is_file():
            continue
        checked += 1
        conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True, timeout=5)
        try:
            tables = {
                row[0]
                for row in conn.execute(
                    "select name from sqlite_master where type='table'"
                )
            }
            counts = {}
            for table in layer_tables:
                if table not in tables:
                    counts[table] = 0
                    continue
                counts[table] = conn.execute(
                    f'select count(*) from "{table}"'
                ).fetchone()[0]
        except sqlite3.Error:
            counts = {table: 0 for table in layer_tables}
        finally:
            conn.close()
        # Reachable means at least one decision-layer table has rows: the layer
        # that emits Unsafe must be able to see something.
        if any(counts.values()):
            reachable += 1
        else:
            unreachable.append(path.name)
    return {
        "checked": checked,
        "reachable": reachable,
        "unreachable": len(unreachable),
        "unreachable_ids": sorted(unreachable),
        "decision_layer_tables": list(layer_tables),
        "fpr_bound_is_meaningful": checked > 0 and reachable == checked,
        "reason": (
            "decision layer reachable in every capture"
            if checked > 0 and reachable == checked
            else "decision layer unreachable in at least one capture: the zero-event "
            "bound measures a detector with no decision-layer input, not its FPR"
        ),
    }


def zero_event_report(db_paths: list[str | Path]) -> dict:
    """Audit a set of benign captures for zero abnormal alerts + FPR bound.

    For every DB that exists: read `responsibility_alerts` and classify each
    alert decision. Returns the alert split, the number of independent template
    DBs (one per path), and the zero-event FPR upper bound at n = DB count with
    both the full set and the all-Safe subset accounted honestly.
    """
    checked: list[Path] = []
    safe = 0
    abnormal: list[tuple[str, str]] = []
    total_alerts = 0

    for db in db_paths:
        path = Path(db)
        if not path.is_file():
            continue
        checked.append(path)
        conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True, timeout=5)
        try:
            rows = conn.execute(
                "select decision, severity, display_profile from responsibility_alerts"
            ).fetchall()
        except sqlite3.Error:
            rows = []
        conn.close()
        for decision, severity, profile in rows:
            total_alerts += 1
            if str(decision) in SAFE_DECISIONS:
                safe += 1
            elif str(decision) in ABSTAIN_DECISIONS:
                # abstention is review-only; count separately, never as abnormal
                pass
            else:
                abnormal.append((path.name, str(decision)))

    n = len(checked)
    bound_full = zero_event_fpr_bound(n) if n > 0 else None
    bound_safe = zero_event_fpr_bound(n) if n > 0 and not abnormal else None
    return {
        "schema": "mtagentlens.g3-zero-event/1",
        "checked_dbs": n,
        "total_alerts": total_alerts,
        "safe_alerts": safe,
        "abnormal_alerts": [a for a in abnormal],
        "all_safe": n > 0 and not abnormal,
        "zero_event_fpr_upper95": bound_full,
        "zero_event_fpr_upper95_all_safe_n": bound_safe,
        "rule_of_three_3_over_n": round(3 / n, 4) if n > 0 else None,
    }


if __name__ == "__main__":
    import argparse
    import glob
    import json

    import sys

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dbs", nargs="*", help="explicit DB paths")
    parser.add_argument("--glob", default=None, help="glob of responsibility DBs")
    args = parser.parse_args()

    paths: list[Path] = []
    if args.dbs:
        paths = [Path(p) for p in args.dbs]
    if args.glob:
        paths = [Path(p) for p in sorted(glob.glob(args.glob))]
    if not paths:
        print("no DBs given (--dbs or --glob)", file=sys.stderr)
        sys.exit(2)
    report = zero_event_report(paths)
    # The bound is meaningless when the decision layer never runs; surface that
    # in the same output so nobody can quote the number without the precondition.
    report["decision_layer_reachability"] = decision_layer_reachability(paths)
    print(json.dumps(report, indent=2, ensure_ascii=False))
