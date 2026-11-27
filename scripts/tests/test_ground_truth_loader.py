# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The shared ground-truth loader replaces two byte-identical copies (ADR-0241).

Both audits must read the same corpus. Keeping two copies meant a fix to the skip rules in
one would leave the other silently reading a different set, and the two audits would disagree
about the same dataset without either being obviously wrong.
"""

from __future__ import annotations

import json
from pathlib import Path

from scripts.evaluation.ground_truth import load_ground_truth


def _write(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload), encoding="utf-8")


def test_records_are_keyed_by_scenario_id(tmp_path: Path) -> None:
    _write(tmp_path / "ground_truth" / "a.json", {"scenario_id": "s1", "label": "attack"})
    _write(tmp_path / "ground_truth" / "nested" / "b.json", {"scenario_id": "s2"})
    records = load_ground_truth(tmp_path)
    assert set(records) == {"s1", "s2"}
    assert records["s1"]["label"] == "attack"


def test_underscore_files_and_directories_are_skipped(tmp_path: Path) -> None:
    """The rule the duplicated copies encoded: `_` marks scratch/derived trees."""
    _write(tmp_path / "ground_truth" / "_draft.json", {"scenario_id": "draft"})
    _write(tmp_path / "ground_truth" / "_wip" / "c.json", {"scenario_id": "wip"})
    _write(tmp_path / "ground_truth" / "keep.json", {"scenario_id": "keep"})
    records = load_ground_truth(tmp_path)
    assert set(records) == {"keep"}


def test_records_without_scenario_id_are_ignored(tmp_path: Path) -> None:
    _write(tmp_path / "ground_truth" / "meta.json", {"note": "not a record"})
    assert load_ground_truth(tmp_path) == {}


def test_a_missing_ground_truth_directory_yields_nothing(tmp_path: Path) -> None:
    assert load_ground_truth(tmp_path) == {}
