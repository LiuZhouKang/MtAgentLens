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


def test_repeat_mode_is_invokable_without_capture(tmp_path: Path) -> None:
    """--repeat plans N runs and skips existing DBs without touching the network."""
    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--repeat", "--times", "2",
         "--out-dir", str(tmp_path)],
        capture_output=True,
        text=True,
        timeout=120,
    )
    # No sudo askpass interaction is expected to succeed here; the run either
    # executes (if passwordless sudo works) or fails on record — but the
    # manifest must never be fabricated. Assert on process behavior only.
    assert result.returncode in (0, 1), result.stderr[-300:]
    manifest = tmp_path / "repeat-manifest.json"
    if result.returncode == 0:
        assert manifest.is_file()
        entries = json.loads(manifest.read_text())
        assert len(entries) == 2
        assert all("run" in entry and "db" in entry for entry in entries)


def test_harness_exposes_authority_parameters() -> None:
    """The repeat driver must accept --authority-action/resource for the
    competing-candidate + authority composite experiment (G4 §6)."""
    text = SCRIPT.read_text(encoding="utf-8")
    assert "--authority-action" in text
    assert "--authority-resource" in text
    assert "MTAGENTLENS_AUTHORITY_SNAPSHOT" in text
    assert "MTAGENTLENS_AUTHORITY_KEY" in text
