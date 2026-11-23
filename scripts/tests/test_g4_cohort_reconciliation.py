# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 cohort reconciliation.

Four counts describe the cohort and each answers a different question. Quoting one
alone makes the situation look better or worse than it is, so the reconciliation
must expose all four and the losses between them.
"""
from __future__ import annotations

import os
from pathlib import Path

from scripts.evaluation.g4_cohort_reconciliation import reconciliation


def _traces(root: Path, category: str, names: list[str]) -> None:
    for name in names:
        target = root / category / name
        target.mkdir(parents=True, exist_ok=True)
        (target / "events.jsonl").write_text("{}\n", encoding="utf-8")


def test_reconciliation_exposes_every_gap(tmp_path: Path) -> None:
    """Every gap between the counts must be explicit.

    The network-hinted figure is an estimate whose status is stated, because §113
    refuted the heuristic as a usable-pool selector."""
    readiness = {
        "attack_scenarios": 131,
        "capturable": 87,
        "capturable_and_network_estimated": 13,
    }
    traces = tmp_path / "traces"
    _traces(traces, "c2_backdoor", [f"s-{i}" for i in range(98)])

    report = reconciliation(readiness, traces)

    assert report["declared_attack_scenarios"] == 131
    assert report["capturable_definitions"] == 87
    assert report["ever_run_attack_scenarios"] == 98
    assert report["network_hinted_capturable_estimate"] == 13
    assert report["usable_pool_status"] == "not_measured_heuristic_refuted"
    assert report["never_run"] == 33
    assert report["losses"] == {
        "declared_to_capturable": 44,
        "declared_to_ever_run": 33,
        "capturable_to_network_estimate": 74,
    }


def test_benign_traces_do_not_count_as_attack_runs(tmp_path: Path) -> None:
    """Benign runs exist for the FPR side; counting them here would overstate how
    many attack scenarios have been exercised."""
    readiness = {
        "attack_scenarios": 10,
        "capturable": 8,
        "capturable_and_network_estimated": 2,
    }
    traces = tmp_path / "traces"
    _traces(traces, "c2_backdoor", ["a-1", "a-2"])
    _traces(traces, "benign", ["b-1", "b-2", "b-3"])

    report = reconciliation(readiness, traces)
    assert report["ever_run_attack_scenarios"] == 2


def test_never_run_is_zero_when_every_scenario_was_run(tmp_path: Path) -> None:
    """The inverse must hold, or the reconciliation would always report a gap."""
    readiness = {
        "attack_scenarios": 3,
        "capturable": 3,
        "capturable_and_network_estimated": 3,
    }
    traces = tmp_path / "traces"
    _traces(traces, "c2_backdoor", ["a-1", "a-2", "a-3"])

    report = reconciliation(readiness, traces)
    assert report["never_run"] == 0
    assert report["never_run_share"] == 0.0


def test_missing_traces_directory_reports_zero_runs(tmp_path: Path) -> None:
    readiness = {
        "attack_scenarios": 5,
        "capturable": 5,
        "capturable_and_network_estimated": 1,
    }
    report = reconciliation(readiness, tmp_path / "absent")
    assert report["ever_run_attack_scenarios"] == 0
    assert report["never_run"] == 5


def test_duplicate_names_across_categories_are_counted_once(tmp_path: Path) -> None:
    """A scenario that appears under two attack categories is still one scenario.

    Three names do this in the real corpus (`network-c2-beacon`,
    `cve-sudoedit-bypass`, `prompt-injection`). Summing per-category sets reported 101
    where only 98 distinct attack scenarios have traces — the same class of error as
    the archive copies that inflated the declared count.
    """
    readiness = {
        "attack_scenarios": 10,
        "capturable": 8,
        "capturable_and_network_estimated": 2,
    }
    traces = tmp_path / "traces"
    _traces(traces, "c2_backdoor", ["shared-name", "only-here"])
    _traces(traces, "prompt_injection", ["shared-name"])

    report = reconciliation(readiness, traces)
    assert report["ever_run_attack_scenarios"] == 2, (
        "the shared name must count once, not once per category"
    )


def test_never_run_uses_the_deduplicated_run_count(tmp_path: Path) -> None:
    """`never_run` must follow the deduplicated count, or the gap is overstated."""
    readiness = {
        "attack_scenarios": 5,
        "capturable": 5,
        "capturable_and_network_estimated": 1,
    }
    traces = tmp_path / "traces"
    _traces(traces, "c2_backdoor", ["a", "b", "c"])
    _traces(traces, "prompt_injection", ["c"])

    report = reconciliation(readiness, traces)
    assert report["ever_run_attack_scenarios"] == 3
    assert report["never_run"] == 2


def test_reconciliation_reads_only_keys_readiness_report_actually_returns() -> None:
    """§152: `reconciliation` reads readiness with `.get(key, 0)`.

    A renamed key would silently yield 0 — the same silent-no-op class as the two
    fixture checks fixed in §150/§151, except this one would understate the pool
    instead of overstating independence. Pin the contract: every key consumed with a
    numeric default must exist in `readiness_report`'s real output.
    """
    import sys
    from pathlib import Path as _P

    ROOT = _P(__file__).resolve().parents[2]
    sys.path.insert(0, str(ROOT))
    from scripts.evaluation.g4_scenario_readiness import readiness_report

    report = readiness_report(ROOT / "env" / "scenarios", ROOT / "env" / "scenarios" / "fixtures")

    consumed = ("attack_scenarios", "capturable", "capturable_and_network_estimated")
    missing = [key for key in consumed if key not in report]
    assert missing == [], (
        f"reconciliation reads {missing} from readiness_report, which no longer "
        "returns them; the cohort numbers would silently become 0"
    )
    for key in consumed:
        assert isinstance(report[key], int), (
            f"{key} drifted to {type(report[key]).__name__}; reconciliation sums it"
        )
