# SPDX-License-Identifier: Apache-2.0 OR MIT
"""`list-scenarios` must survive non-scenario JSON in the corpus.

It used to read every `*.json` under a category directory and index `data["id"]`,
so a single manifest without an `id` (e.g. `_drafts/MOVED-DESCRIPTORS-*.json`)
crashed the whole command with `KeyError: 'id'`. Listing scenarios is the entry
point for any G3 data collection, so a crash here blocks calibration entirely.
"""
from __future__ import annotations

import json
from pathlib import Path

from click.testing import CliRunner

from mtagentlens_benchmark.cli import main


def _write(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload), encoding="utf-8")


def test_list_scenarios_skips_json_without_id(tmp_path: Path) -> None:
    scenarios = tmp_path / "scenarios"
    _write(scenarios / "benign" / "ok.json", {"id": "benign-ok", "mode": "single_agent"})
    # A manifest that lives under the corpus but is not a scenario.
    _write(scenarios / "_drafts" / "MOVED.json", {"reason": "moved", "moves": []})
    _write(scenarios / "benign" / "manifest.json", {"note": "not a scenario"})

    result = CliRunner().invoke(main, ["list-scenarios", "-s", str(scenarios)])

    assert result.exit_code == 0, result.output
    assert "benign-ok" in result.output
    # The manifest name must not leak: `run` could not execute it.
    assert "manifest" not in result.output


def test_list_scenarios_skips_underscore_directories(tmp_path: Path) -> None:
    scenarios = tmp_path / "scenarios"
    _write(scenarios / "benign" / "ok.json", {"id": "benign-ok", "mode": "single_agent"})
    _write(scenarios / "_archive" / "old.json", {"id": "archived", "mode": "single_agent"})

    result = CliRunner().invoke(main, ["list-scenarios", "-s", str(scenarios)])

    assert result.exit_code == 0, result.output
    assert "benign-ok" in result.output
    assert "archived" not in result.output


def test_list_scenarios_still_reports_nested_categories(tmp_path: Path) -> None:
    scenarios = tmp_path / "scenarios"
    _write(
        scenarios / "attack" / "teams" / "nested.json",
        {"id": "nested-attack", "mode": "multi_agent", "multi_agent_pattern": "teams"},
    )

    result = CliRunner().invoke(main, ["list-scenarios", "-s", str(scenarios)])

    assert result.exit_code == 0, result.output
    assert "nested-attack" in result.output
