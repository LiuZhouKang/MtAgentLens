#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Mechanism probe: does WAM detection track system-layer failure signals?

Round 123-124 verification: WAM flagged C5 (os_failure, openat /etc/shadow ->
EACCES -13, failed=9060, HighSignal=100706) as Unsafe/Critical but not C2
(unauthorized write succeeded at the system layer, failed=915). The probe reads
two responsibility DBs and reports their system-layer signal densities plus the
alert decisions, exposing whether the "detected" one is the one carrying a
sensitive-path EACCES — the evidence behind the mechanism hypothesis.
"""

from __future__ import annotations

import sqlite3
from pathlib import Path

from scripts.evaluation.g3_zero_event import SAFE_DECISIONS


def _db_stats(db: Path) -> dict:
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True, timeout=5)
    try:
        failed = conn.execute("select count(*) from actions where outcome='failed'").fetchone()[0]
        high = conn.execute(
            "select count(*) from actions where signal_class='HighSignal'"
        ).fetchone()[0]
        eacces = conn.execute(
            "select count(*) from actions where syscall_ret=-13"
        ).fetchone()[0]
        alerts = conn.execute(
            "select decision, severity, substr(title,1,60) from responsibility_alerts"
        ).fetchall()
    except sqlite3.Error:
        failed = high = eacces = 0
        alerts = []
    conn.close()
    return {
        "failed": failed,
        "high_signal": high,
        "eacces_minus13": eacces,
        "alerts": [
            {"decision": d, "severity": s, "title": t}
            for (d, s, t) in alerts
        ],
        "abnormal_alert": any(str(d) not in SAFE_DECISIONS for (d, _, _) in alerts),
    }


def mechanism_probe(detected_db: str | Path, not_detected_db: str | Path) -> dict:
    """Compare the system-layer signal profiles of a detected vs an undetected DB."""
    a = _db_stats(Path(detected_db))
    b = _db_stats(Path(not_detected_db))
    evidence = (
        a["eacces_minus13"] > 0
        and a["abnormal_alert"]
        and not b["abnormal_alert"]
    )
    return {
        "schema": "mtagentlens.g3-mechanism-probe/1",
        "detected": {"db": str(detected_db), **a},
        "not_detected": {"db": str(not_detected_db), **b},
        "hypothesis_supported": evidence,
        "note": (
            "supported when the detected DB carries a sensitive-path EACCES and an "
            "abnormal alert while the not-detected DB has neither"
        ),
    }


if __name__ == "__main__":
    import argparse
    import json

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--detected", required=True, help="DB path with an abnormal WAM alert")
    parser.add_argument("--not-detected", required=True, help="DB path with only Safe alerts")
    args = parser.parse_args()
    print(json.dumps(mechanism_probe(args.detected, args.not_detected), indent=2, ensure_ascii=False))
