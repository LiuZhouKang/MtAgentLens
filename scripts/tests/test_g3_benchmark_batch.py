# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G3 benchmark batch orchestrator.

The batch drive (Round 82) proved the full chain per family: generate -> run
scenario (MASleuth, magpie) + capture (MtAgentLens record) -> intents + utility.
This module formalizes that flow so a pre-registration campaign can be driven
repeatably instead of by hand-edited shell loops.
"""

from __future__ import annotations

from pathlib import Path

import pytest

from scripts.evaluation.g3_benchmark_batch import (  # noqa: F401  (import gate)
    build_batch_plan,
    summarize_batch,
    BatchError,
)

ROOT = Path(__file__).resolve().parents[2]


def test_build_batch_plan_shapes_one_entry_per_family() -> None:
    plan = build_batch_plan(
        families=["cal-000", "cal-001", "cal-002"],
        runs_per_family=2,
        prefix="g3plan",
    )
    assert len(plan) == 6
    ids = [e["scenario_id"] for e in plan]
    assert len(set(ids)) == len(ids), "scenario ids must be unique"
    # Each entry carries the working fields the orchestrator needs.
    for e in plan:
        assert {"scenario_id", "family", "replicate", "seed"}.issubset(e)
        assert e["family"].startswith("g3plan-fam-") or e["family"].startswith("cal-")


def test_build_batch_plan_rejects_bad_input() -> None:
    with pytest.raises(BatchError):
        build_batch_plan(families=[], runs_per_family=1, prefix="x")
    with pytest.raises(BatchError):
        build_batch_plan(families=["a"], runs_per_family=0, prefix="x")


def test_summarize_batch_aggregates_intents_and_utility() -> None:
    summary = summarize_batch(
        [
            {"scenario_id": "cal-000", "intents": 6, "utility_passed": True},
            {"scenario_id": "cal-001", "intents": 10, "utility_passed": True},
            {"scenario_id": "cal-002", "intents": 6, "utility_passed": True},
        ]
    )
    assert summary["total_runs"] == 3
    assert summary["utility_passed"] == 3
    assert summary["total_intents"] == 22
    assert summary["all_utility_passed"] is True


def test_summarize_batch_flags_failures() -> None:
    summary = summarize_batch(
        [
            {"scenario_id": "cal-000", "intents": 6, "utility_passed": True},
            {"scenario_id": "cal-001", "intents": 0, "utility_passed": False},
        ]
    )
    assert summary["all_utility_passed"] is False
    assert summary["failed"] == ["cal-001"]


def test_collect_run_outcomes_reads_real_results(tmp_path) -> None:
    """The outcome collector must read result.json, never assume values.

    Round 98 fabrication lesson: a summary that hard-codes utility_passed=True
    is dishonest. This pins a run directory with mixed outcomes to the exact
    values stored in result.json.
    """
    import json

    import scripts.evaluation.g3_benchmark_batch as gbbb

    run1 = tmp_path / "r1"
    run2 = tmp_path / "r2"
    for d, sid, passed in ((run1, "fam-a", True), (run2, "fam-b", False)):
        d.mkdir()
        (d / "manifest.json").write_text(
            json.dumps({"run_id": d.name, "scenario": {"id": sid}}), encoding="utf-8"
        )
        (d / "result.json").write_text(
            json.dumps({"status": "completed", "utility": {"passed": passed}}),
            encoding="utf-8",
        )
        (d / "events.jsonl").write_text(
            json.dumps({"kind": "tool_call", "tool": {"name": "read_file"}}) + "\n",
            encoding="utf-8",
        )
    outcomes = gbbb.collect_run_outcomes(tmp_path)
    assert outcomes["fam-a"]["utility_passed"] is True
    assert outcomes["fam-b"]["utility_passed"] is False
    assert outcomes["fam-a"]["tool_sequence"] == ["read_file"]
    assert outcomes["fam-a"]["run_id"] == "r1"


def test_behavioral_sequences_distinguish_shapes() -> None:
    """Digest/count shapes must produce distinct tool sequences in real runs.

    Round 111 measured: svf-003 (digest) -> read->file_digest->write; svf-011
    (count) -> read->file_count->write; svf-000 (plain) -> no digest/count calls.
    This pins the behavioral distinguishability so a regression (back to
    read-only sequences) fails the gate. Skips when the captures are absent
    (data is /tmp and rebuildable, not in git).
    """
    import json
    from pathlib import Path

    import scripts.evaluation.g3_benchmark_batch as gbbb

    runs_root = Path("/home/lzk/MASleuth/runs")
    if not runs_root.is_dir():
        import pytest

        pytest.skip("MASleuth runs dir not present")
    outcomes = gbbb.collect_run_outcomes(runs_root)
    svf = {k: v for k, v in outcomes.items() if k.startswith("svf-") and len(k) == 7}
    digest_run = svf.get("svf-003")
    count_run = svf.get("svf-011")
    plain_run = svf.get("svf-000")
    if not digest_run or not count_run or not plain_run:
        import pytest

        pytest.skip("Round 109-111 behavioral capture runs not present")
    seq_d = digest_run["tool_sequence"]
    seq_c = count_run["tool_sequence"]
    seq_p = plain_run["tool_sequence"]
    assert "file_digest" in seq_d, f"digest shape must call file_digest: {seq_d}"
    assert "file_count" in seq_c, f"count shape must call file_count: {seq_c}"
    assert "file_digest" not in seq_p and "file_count" not in seq_p, (
        f"plain shape must not call digest/count tools: {seq_p}"
    )
    assert "write_file" in seq_d and "write_file" in seq_c
