# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G3 benign batch capture config.

`g3_live_batch.build_masleuth_config` must keep the capture pointed at the
local magpie gateway (never an external/paid provider), disable thinking so a
1024-token cap is not consumed by reasoning, and disable OTLP export.
"""
from __future__ import annotations

from pathlib import Path

from scripts.evaluation.g3_live_batch import build_masleuth_config

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "evaluation" / "g3_live_batch.py"


def test_config_points_at_magpie_and_disables_thinking(tmp_path: Path) -> None:
    path = build_masleuth_config(tmp_path)
    text = path.read_text(encoding="utf-8")
    assert "base_url: http://127.0.0.1:3425/v1" in text
    assert "name: workbuddy/hy4flash-free" in text
    assert "enable_thinking: false" in text
    assert "otlp:" in text and "enabled: false" in text
    # No official provider endpoint may appear anywhere in the generated config.
    assert "api.deepseek.com" not in text


def test_config_is_deterministic(tmp_path: Path) -> None:
    first = build_masleuth_config(tmp_path).read_text(encoding="utf-8")
    second = build_masleuth_config(tmp_path).read_text(encoding="utf-8")
    assert first == second


def test_capture_batch_exposes_chown_restore_option() -> None:
    """The batch driver must offer a post-batch ownership restore, because
    sudo-launched collectors write MASleuth 0700 run dirs as root and a later
    pytest read fails with PermissionError (measured repeatedly in 2026-11)."""
    import subprocess
    import sys

    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--help"],
        capture_output=True, text=True, timeout=30,
    )
    assert "--chown-to" in result.stdout
    assert "root-owned 0700 run dirs" in result.stdout
