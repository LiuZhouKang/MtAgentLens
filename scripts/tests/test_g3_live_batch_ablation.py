# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The live batch must support ablation flags (ADR-0102).

ADR-0101 measured that the Observer's chunked LLM review accounts for 71 of the
87 seconds finalize takes. Whether that is worth paying is an empirical question —
it needs an A/B run, which needs the harness to pass collector flags through.

Without this the ablation can only be done by editing the script, which makes the
comparison unreproducible.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from scripts.evaluation.g3_live_batch import build_collector_cmd  # noqa: E402


def test_extra_collector_args_are_appended_in_order() -> None:
    cmd = build_collector_cmd(
        collector_bin="/bin/true",
        comm="node",
        askpass="/tmp/askpass",
        collector_env={"MTAGENTLENS_AGENT_COMMS": "python"},
        out_log=Path("/tmp/run.log"),
        duration_s=30,
        extra_args=["--disable-responsibility-observer"],
    )
    assert "--disable-responsibility-observer" in cmd
    # After the subcommand and its options, before nothing else that would swallow it.
    assert cmd.index("--disable-responsibility-observer") > cmd.index("record")


def test_no_extra_args_keeps_the_command_unchanged() -> None:
    base = build_collector_cmd(
        collector_bin="/bin/true",
        comm="node",
        askpass="/tmp/askpass",
        collector_env={"MTAGENTLENS_AGENT_COMMS": "python"},
        out_log=Path("/tmp/run.log"),
        duration_s=30,
    )
    with_empty = build_collector_cmd(
        collector_bin="/bin/true",
        comm="node",
        askpass="/tmp/askpass",
        collector_env={"MTAGENTLENS_AGENT_COMMS": "python"},
        out_log=Path("/tmp/run.log"),
        duration_s=30,
        extra_args=[],
    )
    assert base == with_empty


def test_the_cli_exposes_a_repeatable_flag() -> None:
    source = (ROOT / "scripts/evaluation/g3_live_batch.py").read_text(encoding="utf-8")
    assert '"--collector-arg"' in source
    assert 'action="append"' in source
