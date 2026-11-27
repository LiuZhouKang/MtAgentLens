# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0261: the CLI `--help` descriptions are gated.

ADR-0260's swap — `serve` described as doctor's job, `doctor` blank — is invisible to every
tool: `--help` is prose, and neither the compiler nor clap checks that a description exists or
describes the right command. So the gate runs the real binary and parses its Commands section,
because reading the source can only prove a `///` exists, not what clap prints.

A counter-proof: deleting doctor's doc comment and rebuilding makes the gate fail with
`subcommands with no --help description: ['doctor']`.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GATE = ROOT / "scripts/tests/test_cli_help_descriptions.py"
ADR = ROOT / "docs" / "adr" / "0261-the-cli-help-descriptions-are-gated.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_gate_runs_the_binary() -> None:
    source = _text(GATE)
    assert "subprocess.run" in source
    assert "--help" in source


def test_the_gate_checks_both_conditions() -> None:
    source = _text(GATE)
    assert "subcommands with no --help description" in source
    assert 'entries["serve"]' in source


def test_adr_records_why_the_source_check_is_insufficient() -> None:
    text = _text(ADR)
    assert "只能检查 `///` 是否存在" in text
    assert "必须跑二进制" in text


def test_adr_admits_it_cannot_check_accuracy() -> None:
    text = _text(ADR)
    assert "描述准确" in text
    assert "防不了「错」" in text or "防不了" in text
