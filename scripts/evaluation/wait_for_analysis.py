# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Wait until a capture's phase-2 analysis has been persisted, then report the verdict.

`record` exiting does not mean the database is complete: after SIGINT the collector still runs
traceback/claims/alerts and persists them. Querying `responsibility_alerts` or
`runs.final_decision` in that window returns zero/None, which reads exactly like "no alerts" —
a mistake made three times (ADR-0281, ADR-0284, ADR-0285) and each time recorded as a finding.

This module makes the wait explicit: `wait_for_analysis` polls a database until the run carries
a verdict or a `frozen-analysis` checkpoint plus a `final_alert_id`, and raises on timeout so a
caller reports "analysis incomplete" instead of "zero alerts".
"""

from __future__ import annotations

import sqlite3
import time
from dataclasses import dataclass
from pathlib import Path


class AnalysisIncomplete(RuntimeError):
    """The capture's phase-2 analysis never finished persisting."""


@dataclass(frozen=True)
class AnalysisOutcome:
    """What a finished capture says about itself."""

    decision: str | None
    severity: str | None
    alert_id: str | None
    provenance: tuple[str, ...]
    alert_rows: int
    checkpoints: tuple[str, ...]

    @property
    def complete(self) -> bool:
        """Whether phase 2 has persisted its conclusion.

        A run can settle on a verdict without producing an alert row — measured, 9 of the 209
        local captures are `Uncertain` with no `final_alert_id`. Requiring an alert id would
        report those as "analysis incomplete" forever (ADR-0287). The verdict plus a
        `frozen-analysis` checkpoint is enough: that checkpoint is only written by phase 2.
        """
        return self.decision is not None and (
            self.alert_id is not None or "frozen-analysis" in self.checkpoints
        )


def _read(db_path: Path) -> AnalysisOutcome:
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        tables = {
            name for (name,) in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")
        }
        if "runs" not in tables:
            return AnalysisOutcome(None, None, None, (), 0, ())
        row = conn.execute(
            "SELECT final_decision, final_severity, final_alert_id, decision_provenance_json "
            "FROM runs ORDER BY started_at_ns DESC LIMIT 1"
        ).fetchone()
        if row is None:
            return AnalysisOutcome(None, None, None, (), 0, ())
        decision, severity, alert_id, provenance_json = row
        alert_rows = (
            conn.execute("SELECT count(*) FROM responsibility_alerts").fetchone()[0]
            if "responsibility_alerts" in tables
            else 0
        )
        checkpoints = (
            tuple(
                sorted(
                    name
                    for (name,) in conn.execute(
                        "SELECT DISTINCT checkpoint_kind FROM analysis_checkpoints"
                    )
                )
            )
            if "analysis_checkpoints" in tables
            else ()
        )
    finally:
        conn.close()
    provenance: tuple[str, ...] = ()
    if provenance_json:
        import json

        try:
            provenance = tuple(json.loads(provenance_json))
        except (TypeError, ValueError):
            provenance = ()
    return AnalysisOutcome(decision, severity, alert_id, provenance, alert_rows, checkpoints)


def wait_for_analysis(
    db_path: Path,
    *,
    timeout_s: float = 120.0,
    poll_s: float = 1.0,
) -> AnalysisOutcome:
    """Poll `db_path` until the analysis is persisted, or raise `AnalysisIncomplete`."""
    deadline = time.monotonic() + timeout_s
    last: AnalysisOutcome | None = None
    while True:
        if db_path.is_file():
            last = _read(db_path)
            # A verdict with an alert id is the strongest signal; a frozen-analysis checkpoint
            # plus an alert id also means phase 2 ran even if the verdict stayed unknown.
            if last.complete:
                return last
        if time.monotonic() >= deadline:
            detail = "no database" if last is None else f"last seen: {last}"
            raise AnalysisIncomplete(
                f"analysis did not finish persisting within {timeout_s:.0f}s ({detail})"
            )
        time.sleep(poll_s)
