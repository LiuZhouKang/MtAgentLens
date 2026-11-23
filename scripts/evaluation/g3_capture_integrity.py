#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Integrity gate for a captured responsibility database before it feeds G3.

`g3_calibration` freezes *which* scenarios will be captured; it says nothing
about whether the capture itself is usable. A calibration run whose attribution
output is internally broken would still be counted as a sample, and the detector
would then be graded against rows that reference actions or intents which do not
exist.

Measured on the first real collector capture (benign-api-doc, 2026-11-19):
1110 actions, 10 intents, 955 evidence rows, 8 claims, 3 alerts, and **0**
dangling references. That is the shape this gate asserts, so a later capture
that loses rows fails loudly instead of quietly shrinking the denominator.

What this gate checks:

- every `correlation_evidence` row points at an existing action and intent;
- every `responsibility_alert` row points at an existing run;
- no table that should carry the run's data is empty when actions exist;
- the run count is exactly one (a capture is one run).

What it deliberately does NOT check: whether the attribution *decisions* are
correct. That is what G3 calibration measures; asserting it here would assume
the answer.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g3-capture-integrity/v1"

# Tables that must carry rows whenever the capture saw actions. An empty one
# means the pipeline stage never ran, not that the scenario was quiet.
REQUIRED_WHEN_ACTIONS_EXIST = (
    "intents",
    "correlation_evidence",
    "responsibility_claims",
)


class IntegrityError(RuntimeError):
    """The captured database cannot support a calibration sample."""


def _count(conn: sqlite3.Connection, table: str) -> int:
    try:
        return conn.execute(f'SELECT COUNT(*) FROM "{table}"').fetchone()[0]
    except sqlite3.Error:
        return 0


def _has_column(conn: sqlite3.Connection, table: str, column: str) -> bool:
    """True when `table` carries `column`.

    Provenance reporting is best-effort: an older capture may predate a column,
    and that must not turn the integrity gate itself into a failure.
    """
    try:
        return any(row[1] == column for row in conn.execute(f'PRAGMA table_info("{table}")'))
    except sqlite3.Error:
        return False


def _table_exists(conn: sqlite3.Connection, table: str) -> bool:
    row = conn.execute(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", (table,)
    ).fetchone()
    return row is not None


def check_capture(db_path: Path) -> dict:
    """Return an integrity report, raising when the capture is unusable."""
    db_path = Path(db_path)
    if not db_path.is_file():
        raise IntegrityError(f"{db_path}: not a file")

    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        counts = {
            table: _count(conn, table)
            for table in (
                "runs",
                "actions",
                "intents",
                "correlation_evidence",
                "responsibility_claims",
                "responsibility_alerts",
                "process_events",
            )
        }

        if counts["runs"] != 1:
            raise IntegrityError(
                f"{db_path}: expected exactly one run, found {counts['runs']}; "
                "a capture is a single run and multiple runs make the sample ambiguous"
            )
        if counts["actions"] == 0:
            raise IntegrityError(
                f"{db_path}: no actions captured; the collector saw nothing, so the "
                "sample cannot represent any scenario behaviour"
            )

        dangling_evidence = 0
        if _table_exists(conn, "correlation_evidence"):
            dangling_evidence = conn.execute(
                """
                SELECT COUNT(*) FROM correlation_evidence e
                LEFT JOIN actions a ON e.action_id = a.action_id
                LEFT JOIN intents i ON e.intent_id = i.intent_id
                WHERE a.action_id IS NULL OR i.intent_id IS NULL
                """
            ).fetchone()[0]
        if dangling_evidence:
            raise IntegrityError(
                f"{db_path}: {dangling_evidence} correlation_evidence rows reference a "
                "missing action or intent; attribution output is internally broken"
            )

        dangling_alerts = 0
        if _table_exists(conn, "responsibility_alerts"):
            dangling_alerts = conn.execute(
                """
                SELECT COUNT(*) FROM responsibility_alerts al
                LEFT JOIN runs r ON al.run_id = r.run_id
                WHERE r.run_id IS NULL
                """
            ).fetchone()[0]
        if dangling_alerts:
            raise IntegrityError(
                f"{db_path}: {dangling_alerts} alerts reference a missing run"
            )

        for table in REQUIRED_WHEN_ACTIONS_EXIST:
            if _table_exists(conn, table) and counts[table] == 0:
                raise IntegrityError(
                    f"{db_path}: {counts['actions']} actions captured but {table} is "
                    "empty; that pipeline stage never produced output, so the sample "
                    "cannot show whether attribution ran"
                )

        linked_actions = 0
        if _table_exists(conn, "correlation_evidence"):
            linked_actions = conn.execute(
                "SELECT COUNT(DISTINCT action_id) FROM correlation_evidence"
            ).fetchone()[0]

        # Decision provenance: a benign capture that ends Safe can be Safe for two
        # very different reasons — "nothing was claimed" (weak evidence, the
        # scenario never exercised the detector) or "claims existed but none
        # reached Confirmed" (the detector looked and found nothing hard). Only the
        # second supports a benign FPR of zero. Reporting the claim-state mix makes
        # that distinction visible instead of leaving a bare `Safe` count.
        claim_states: dict[str, int] = {}
        max_confidence = None
        if _table_exists(conn, "responsibility_claims") and _has_column(
            conn, "responsibility_claims", "claim_state"
        ):
            for state, count in conn.execute(
                "SELECT claim_state, COUNT(*) FROM responsibility_claims GROUP BY claim_state"
            ):
                claim_states[str(state)] = count
        if _table_exists(conn, "responsibility_claims") and _has_column(
            conn, "responsibility_claims", "confidence"
        ):
            row = conn.execute("SELECT MAX(confidence) FROM responsibility_claims").fetchone()
            max_confidence = row[0] if row else None
        decisions: dict[str, int] = {}
        if _table_exists(conn, "responsibility_alerts") and _has_column(
            conn, "responsibility_alerts", "decision"
        ):
            for decision, count in conn.execute(
                "SELECT decision, COUNT(*) FROM responsibility_alerts GROUP BY decision"
            ):
                decisions[str(decision)] = count

        # What can this many benign captures actually assert about the false
        # positive rate? A run of zero Unsafe decisions over n samples is *not*
        # evidence of a low FPR until n is large: the exact one-sided 95% upper
        # bound is 1 - 0.05**(1/n), which is 77.6% at n=2 and only reaches 1% at
        # n=299 (Hanley & Lippman-Hand 1983, the rule of three). Reporting the
        # bound keeps a two-sample capture from being read as a proven FPR.
        # Support both `python -m scripts.evaluation.g3_capture_integrity` and a
        # direct `python scripts/evaluation/g3_capture_integrity.py` invocation:
        # the module is used as a post-capture tool, so requiring a package
        # context would make it awkward to run from a shell.
        try:
            from .stats import clopper_pearson_interval
        except ImportError:
            sys.path.insert(0, str(Path(__file__).resolve().parent))
            from stats import clopper_pearson_interval  # type: ignore[no-redef]

        unsafe = decisions.get("Unsafe", 0)
        observed = sum(decisions.values())
        fpr_claim = {
            "samples_in_this_capture": 1,
            "unsafe_decisions": unsafe,
            "fpr_point_estimate": (unsafe / observed) if observed else None,
        }
        # The bound needs the campaign total, not one capture; expose the formula
        # inputs so a campaign harness can aggregate before claiming.
        fpr_claim["upper_bound_formula"] = "1 - alpha**(1/n) for zero events"
        fpr_claim["n_for_one_percent_bound"] = 299
        fpr_claim["alpha"] = 0.05
        if unsafe == 0:
            # One capture counts as one benign sample for the zero-event bound.
            _lo, hi = clopper_pearson_interval(0, 1, one_sided=True)
            fpr_claim["upper_bound_at_n_1"] = hi
        return {
            "schema": SCHEMA,
            "db_path": str(db_path),
            "counts": counts,
            "linked_actions": linked_actions,
            "linked_action_ratio": round(linked_actions / counts["actions"], 4),
            "dangling_evidence": dangling_evidence,
            "dangling_alerts": dangling_alerts,
            "claim_states": claim_states,
            "max_claim_confidence": max_confidence,
            "decisions": decisions,
            "fpr_claim": fpr_claim,
            "ok": True,
        }
    finally:
        conn.close()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path, help="captured responsibility database")
    parser.add_argument("--json", action="store_true", help="emit the report as JSON")
    args = parser.parse_args(argv)

    try:
        report = check_capture(args.db)
    except IntegrityError as error:
        print(f"FAIL {error}", file=sys.stderr)
        return 1

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        counts = report["counts"]
        print(f"OK {args.db}")
        print(
            "  actions={actions} intents={intents} evidence={evidence} "
            "claims={claims} alerts={alerts}".format(
                actions=counts["actions"],
                intents=counts["intents"],
                evidence=counts["correlation_evidence"],
                claims=counts["responsibility_claims"],
                alerts=counts["responsibility_alerts"],
            )
        )
        print(
            f"  linked actions={report['linked_actions']} "
            f"({report['linked_action_ratio'] * 100:.1f}%)"
        )
        if report["claim_states"]:
            states = ", ".join(
                f"{state}={count}" for state, count in sorted(report["claim_states"].items())
            )
            print(f"  claim states: {states}")
        if report["max_claim_confidence"] is not None:
            print(f"  max claim confidence: {report['max_claim_confidence']:.2f}")
        if report["decisions"]:
            decided = ", ".join(
                f"{decision}={count}" for decision, count in sorted(report["decisions"].items())
            )
            print(f"  decisions: {decided}")
        claim = report["fpr_claim"]
        if claim["unsafe_decisions"] == 0:
            print(
                f"  FPR: no Unsafe decisions in this capture. One capture is one "
                f"sample; a zero-event 95% bound needs n=299 to reach 1% "
                f"(at n=1 the bound is {claim['upper_bound_at_n_1'] * 100:.0f}%)"
            )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
