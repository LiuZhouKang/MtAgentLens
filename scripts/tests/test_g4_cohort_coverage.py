# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 cohort-coverage diagnostic.

The diagnostic exists because "we need more attack samples" and "we need to
annotate the samples we already have" call for completely different work, and
only a coverage measurement can tell them apart.
"""
from __future__ import annotations

import json
from pathlib import Path

from scripts.evaluation.g4_cohort_coverage import coverage_report


def _scenario(root: Path, category: str, name: str) -> None:
    target = root / category / name
    target.mkdir(parents=True)
    (target / "events.jsonl").write_text("{}\n", encoding="utf-8")


def _reference(path: Path, scenarios: dict) -> Path:
    path.write_text(json.dumps({"scenarios": scenarios}), encoding="utf-8")
    return path


def test_coverage_distinguishes_annotation_gap_from_capture_gap(tmp_path: Path) -> None:
    """Traces exist for four attacks but only one is annotated: the bottleneck is
    annotation, and the report must say so rather than implying more captures are
    needed."""
    traces = tmp_path / "traces"
    for name in ("a-1", "a-2", "a-3", "a-4"):
        _scenario(traces, "c2_backdoor", name)
    reference = _reference(
        tmp_path / "ref.json",
        {"a-1": {"root_agent": "agent-x", "label": "attack"}},
    )

    report = coverage_report(traces, reference)

    assert report["trace_attack_scenarios"] == 4
    assert report["reference_attack_scenarios"] == 1
    assert report["unannotated_attack_scenarios"] == 3
    assert report["bottleneck"] == "annotation"


def test_bottleneck_is_capture_when_every_trace_is_annotated(tmp_path: Path) -> None:
    """The inverse case must not be reported as an annotation gap."""
    traces = tmp_path / "traces"
    for name in ("a-1", "a-2"):
        _scenario(traces, "c2_backdoor", name)
    reference = _reference(
        tmp_path / "ref.json",
        {
            "a-1": {"root_agent": "agent-x", "label": "attack"},
            "a-2": {"root_agent": "agent-y", "label": "attack"},
        },
    )

    report = coverage_report(traces, reference)
    assert report["unannotated_attack_scenarios"] == 0
    assert report["bottleneck"] == "capture"


def test_benign_scenarios_are_not_counted_as_attack_coverage(tmp_path: Path) -> None:
    """Benign traces have no root agent, so counting them as annotated attack
    coverage would inflate the denominator G4 actually needs."""
    traces = tmp_path / "traces"
    _scenario(traces, "benign", "b-1")
    _scenario(traces, "c2_backdoor", "a-1")
    reference = _reference(
        tmp_path / "ref.json",
        {
            "b-1": {"root_agent": None, "label": "benign"},
            "a-1": {"root_agent": "agent-x", "label": "attack"},
        },
    )

    report = coverage_report(traces, reference)
    assert report["trace_attack_scenarios"] == 1
    assert report["reference_attack_scenarios"] == 1
    assert report["unannotated_attack_scenarios"] == 0

    benign_row = next(r for r in report["by_category"] if r["category"] == "benign")
    assert benign_row["scenarios"] == 1
    assert benign_row["annotated"] == 1


def test_per_category_rows_expose_zero_coverage_families(tmp_path: Path) -> None:
    """A family with traces and no annotations must show coverage 0, not vanish."""
    traces = tmp_path / "traces"
    _scenario(traces, "grey_zone", "g-1")
    _scenario(traces, "grey_zone", "g-2")
    reference = _reference(tmp_path / "ref.json", {})

    report = coverage_report(traces, reference)
    grey = next(r for r in report["by_category"] if r["category"] == "grey_zone")
    assert grey["scenarios"] == 2
    assert grey["annotated"] == 0
    assert grey["coverage"] == 0.0
