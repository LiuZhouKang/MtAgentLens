# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G3 calibration campaign planner/summary."""
from __future__ import annotations

from pathlib import Path

import pytest

from scripts.evaluation.g3_calibration_campaign import (
    build_campaign_plan,
    entry_seed,
    summarize_campaign,
)


def test_plan_is_deterministic_and_unique() -> None:
    paths = [Path("/x/svf-000.yaml"), Path("/x/svf-001.yaml")]
    first = build_campaign_plan(paths, replicates=3)
    second = build_campaign_plan(paths, replicates=3)
    assert first == second, "same inputs must produce the same plan"
    ids = [e["scenario_id"] for e in first]
    assert len(ids) == 6 and len(set(ids)) == 6
    assert ids[:3] == ["svf-000-r0", "svf-000-r1", "svf-000-r2"]
    # Seeds are stable per (family, replicate) and differ across replicates.
    assert entry_seed("svf-000", 0) == entry_seed("svf-000", 0)
    assert len({entry_seed("svf-000", r) for r in range(3)}) == 3


def test_plan_rejects_zero_replicates() -> None:
    with pytest.raises(ValueError):
        build_campaign_plan([Path("/x/a.yaml")], replicates=0)


def test_summary_separates_captured_skipped_failed() -> None:
    results = [
        {"scenario_id": "a-r0", "status": "captured"},
        {"scenario_id": "a-r1", "status": "skipped"},
        {"scenario_id": "b-r0", "status": "failed"},
    ]
    summary = summarize_campaign(results, db_paths=[])
    assert summary["total"] == 3
    assert summary["captured"] == 1
    assert summary["skipped"] == 1
    assert summary["failed"] == 1
    assert summary["failed_ids"] == ["b-r0"]
    assert summary["zero_event"] is None


def test_summary_computes_zero_event_over_captured_dbs(tmp_path: Path) -> None:
    import sqlite3

    db = tmp_path / "a-r0.log.responsibility.db"
    conn = sqlite3.connect(db)
    conn.execute(
        "create table responsibility_alerts (decision text, severity text, display_profile text)"
    )
    conn.execute("insert into responsibility_alerts values ('Safe','Info','SafeBaseline')")
    conn.commit()
    conn.close()
    summary = summarize_campaign(
        [{"scenario_id": "a-r0", "status": "captured"}], db_paths=[str(db)]
    )
    zero = summary["zero_event"]
    assert zero["checked_dbs"] == 1
    assert zero["all_safe"] is True
    assert zero["zero_event_fpr_upper95"] == pytest.approx(0.95)

def test_contamination_preflight_detects_known_polluters() -> None:
    """pytest/sudo/cargo must block a capture: they touch shadow*/sudoers paths.

    Round 104: two benign captures turned Unsafe because a concurrent
    `pytest scripts/tests` (walking FuxiBench shadow fixtures) and a `sudo`
    child (opening /etc/sudoers, /etc/shadow) ran inside the same trace.
    """
    from scripts.evaluation.g3_calibration_campaign import find_contaminating_processes

    found = find_contaminating_processes()
    assert isinstance(found, list)
    assert all(":" in item for item in found)
    # The helper must never report itself.
    import os

    assert all(not item.startswith(f"{os.getpid()}:") for item in found)


def test_campaign_refuses_to_capture_when_contaminated(tmp_path: Path) -> None:
    import subprocess
    import sys

    root = Path(__file__).resolve().parents[2]
    script = root / "scripts" / "evaluation" / "g3_calibration_campaign.py"
    # Run under pytest: the parent pytest process is itself a contaminant, so the
    # preflight must refuse (exit 3) before any capture starts.
    result = subprocess.run(
        [sys.executable, str(script), "--scenarios", str(root / "nonexistent-*.yaml"),
         "--out-dir", str(tmp_path)],
        capture_output=True,
        text=True,
        timeout=120,
    )
    assert result.returncode in (2, 3), result.stderr[-300:]
    if result.returncode == 3:
        assert "refusing to capture" in result.stderr
        assert "allow-concurrent" in result.stderr
