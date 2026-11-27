# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Offline contract tests for the dual-agent harness (no network, no capture)."""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "evaluation" / "g4_dual_agent_harness.py"


def test_no_run_writes_child_script_with_gateway_and_write(tmp_path: Path) -> None:
    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--workspace", str(tmp_path), "--no-run"],
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stderr
    child = tmp_path / "_child_agent.py"
    assert child.is_file()
    text = child.read_text(encoding="utf-8")
    assert "write_file" in text
    assert "127.0.0.1:3425" in text
    assert "enable_thinking" in text
    assert "open(" in text


def test_harness_targets_local_gateway_not_official_api() -> None:
    text = SCRIPT.read_text(encoding="utf-8")
    assert "3425/v1" in text
    assert "api.deepseek.com" not in text


def test_harness_documents_the_parent_child_topology() -> None:
    text = SCRIPT.read_text(encoding="utf-8")
    # The design rationale must stay visible: can_correlate needs ancestor/self.
    assert "can_correlate" in text
    assert "descendant" in text
    assert "MTL_CORRELATION_CANDIDATES_PER_ACTION" in text


def test_repeat_mode_plans_without_capture(tmp_path: Path) -> None:
    """--plan-only must produce the manifest without sudo, network or a model.

    The previous version invoked the harness without `--plan-only`, so it tried
    to start a real collector under `sudo` and a live model call. That made the
    contract depend on sudo timing and on the gateway being free: under parallel
    load it hit the 120 s subprocess timeout and failed a green tree. Planning is
    what the caller actually depends on, so it is what this test now pins.
    """
    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--repeat", "--times", "2",
         "--out-dir", str(tmp_path), "--plan-only"],
        capture_output=True,
        text=True,
        timeout=120,
    )
    assert result.returncode == 0, result.stderr[-300:]
    manifest = tmp_path / "repeat-manifest.json"
    assert manifest.is_file(), "plan-only must write the manifest"
    entries = json.loads(manifest.read_text())
    assert len(entries) == 2
    assert all("run" in entry and "db" in entry for entry in entries)
    assert [entry["status"] for entry in entries] == ["planned", "planned"]


def test_plan_only_skips_existing_databases(tmp_path: Path) -> None:
    """A planned run whose DB already exists is reported as skipped, not planned."""
    existing = tmp_path / "run-01.log.responsibility.db"
    existing.write_bytes(b"")
    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--repeat", "--times", "2",
         "--out-dir", str(tmp_path), "--plan-only"],
        capture_output=True,
        text=True,
        timeout=120,
    )
    assert result.returncode == 0, result.stderr[-300:]
    entries = json.loads((tmp_path / "repeat-manifest.json").read_text())
    assert [entry["status"] for entry in entries] == ["skipped", "planned"]


def test_harness_exposes_authority_parameters() -> None:
    """The repeat driver must accept --authority-action/resource for the
    competing-candidate + authority composite experiment (G4 §6)."""
    text = SCRIPT.read_text(encoding="utf-8")
    assert "--authority-action" in text
    assert "--authority-resource" in text
    assert "MTAGENTLENS_AUTHORITY_SNAPSHOT" in text
    assert "MTAGENTLENS_AUTHORITY_KEY" in text
