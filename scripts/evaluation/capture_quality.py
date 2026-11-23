#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Decide whether a capture is trustworthy enough to analyse.

Three independent things can make a capture unusable, and each was found the hard
way during the G4 investigation:

1. **Not finalized.** `runs.ended_at_ns` stays NULL when the collector is killed
   before Phase 2 (§124: my own `timeout` truncated one capture in five). Such a
   database is a valid SQLite file with an empty evidence table, so every
   structural check passes while the run is incomplete.
2. **Dropped events.** `datasets/FuxiBench/evidence/validation/DIAGNOSIS.md`
   recorded `ringbuf_full` losses of 55.0% (atlas) and 52.9% (credential) on
   2026-10-25. A capture that dropped half its events describes half the run.
   The counters live in the collector log's `PROCESS_RINGBUF_STATS` line.
3. **Dangling evidence references.** Claims citing evidence ids that no table
   stores (§118). Measured 0 on a clean capture (§123), hundreds-to-thousands on
   truncated ones.

Any G4 number taken from a capture that fails one of these is not a measurement of
the system — it is a measurement of the capture. This tool reports all three so a
verdict cannot be quoted without its quality context.

It reads only; it never repairs.
"""
from __future__ import annotations

import argparse
import json
import re
import sqlite3
import sys
from pathlib import Path

SCHEMA = "mtagentlens.capture-quality/1"

# Counters that must all be zero for a capture to describe the whole run.
DROP_COUNTERS = (
    "dropped_events",
    "ringbuf_full_dropped",
    "pending_table_dropped",
    "user_read_dropped",
    "send_meta_dropped",
    "rate_limit_drops",
    "aggregation_table_full",
)

_STATS_LINE = re.compile(r"PROCESS_RINGBUF_STATS\W*(\{.*?\})")


def _finalization(conn: sqlite3.Connection) -> tuple[bool, str]:
    try:
        rows = conn.execute("SELECT run_id, ended_at_ns FROM runs").fetchall()
    except sqlite3.Error:
        return False, "runs_table_unavailable"
    if not rows:
        return False, "no_run_row"
    open_runs = [run_id for run_id, ended in rows if ended is None]
    if open_runs:
        return False, f"run_not_finalized:{open_runs[0]}"
    return True, "finalized"


def _dangling(conn: sqlite3.Connection) -> tuple[int, int]:
    """(cited, dangling) evidence-reference counts."""
    cited: set[str] = set()
    try:
        for (raw,) in conn.execute(
            "SELECT evidence_refs_json FROM responsibility_claims"
        ):
            try:
                refs = json.loads(raw) if raw else []
            except (TypeError, ValueError):
                refs = []
            cited.update(str(ref) for ref in refs)
    except sqlite3.Error:
        return 0, 0

    stored: set[str] = set()
    try:
        for (value,) in conn.execute("SELECT evidence_id FROM correlation_evidence"):
            stored.add(str(value))
    except sqlite3.Error:
        pass
    try:
        for column in ("phase1_evidence_id", "phase2_evidence_id"):
            try:
                for (value,) in conn.execute(
                    f"SELECT {column} FROM evidence_refinements WHERE {column} IS NOT NULL"
                ):
                    stored.add(str(value))
            except sqlite3.Error:
                continue
    except sqlite3.Error:
        pass
    return len(cited), len(cited - stored)


def _drops_from_log(log_path: Path | None) -> tuple[dict[str, int] | None, str]:
    """Latest PROCESS_RINGBUF_STATS counters, or None when the log has none."""
    if log_path is None or not Path(log_path).is_file():
        return None, "log_missing"
    try:
        text = Path(log_path).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None, "log_unreadable"
    matches = _STATS_LINE.findall(text)
    if not matches:
        return None, "no_stats_line"
    try:
        stats = json.loads(matches[-1])
    except json.JSONDecodeError:
        return None, "stats_unparsable"
    return {name: int(stats.get(name, 0) or 0) for name in DROP_COUNTERS}, "ok"


def quality_report(db_path: Path, log_path: Path | None = None) -> dict:
    db_path = Path(db_path)
    if not db_path.is_file():
        return {"schema": SCHEMA, "status": "NO_DATA", "db_path": str(db_path)}

    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        finalized, finalize_reason = _finalization(conn)
        cited, dangling = _dangling(conn)
    finally:
        conn.close()

    drops, drops_reason = _drops_from_log(log_path)
    # `dropped_events` is the total; the per-cause counters are its breakdown, so
    # summing them double-counts. Take the largest single figure instead: a capture
    # is only clean when every counter is zero, and the reported total should be the
    # run's own total when present.
    if drops is None:
        dropped_total = None
    else:
        dropped_total = max(
            [drops.get("dropped_events", 0)] + [value for value in drops.values()]
        )

    checks = {
        "finalized": {"ok": finalized, "detail": finalize_reason},
        "no_dropped_events": {
            "ok": (dropped_total == 0) if dropped_total is not None else None,
            "detail": drops_reason if drops is None else dict(drops),
        },
        "references_resolve": {
            # A capture whose claims cite nothing answers "0 dangling" vacuously.
            # ADR-0034 option B (drop every phase-1 citation) would land exactly
            # there: the gate would go green while no claim is backed by evidence.
            # Zero citations means the property could not be exercised, which is
            # `unverified`, not `usable`.
            "ok": (dangling == 0) if cited > 0 else None,
            "detail": {
                "cited": cited,
                "dangling": dangling,
                **(
                    {"reason": "claims cite no evidence, so resolution was not exercised"}
                    if cited == 0
                    else {}
                ),
            },
        },
    }
    # `None` means "could not check", which is not the same as "passed".
    unknown = [name for name, entry in checks.items() if entry["ok"] is None]
    failed = [name for name, entry in checks.items() if entry["ok"] is False]

    if failed:
        verdict = "unusable"
    elif unknown:
        verdict = "unverified"
    else:
        verdict = "usable"

    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "db_path": str(db_path),
        "log_path": str(log_path) if log_path else None,
        "checks": checks,
        "failed": failed,
        "unknown": unknown,
        "dropped_events_total": dropped_total,
        "verdict": verdict,
        "note": (
            "a capture that fails any check measures the capture, not the system; "
            "'unverified' means a check could not be evaluated (e.g. no collector log) "
            "and must not be read as passing"
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path)
    parser.add_argument("--log", type=Path, help="collector.log holding PROCESS_RINGBUF_STATS")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = quality_report(args.db, args.log)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "verdict": report.get("verdict"),
                "failed": report.get("failed"),
                "unknown": report.get("unknown"),
                "dropped_events_total": report.get("dropped_events_total"),
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
