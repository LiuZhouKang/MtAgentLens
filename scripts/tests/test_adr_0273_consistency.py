# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0273: every EXEC was recorded twice, once with arguments and once with bare comm.

ADR-0272 concluded arguments were lost in 94% of EXEC events. That was wrong: the same pid and
timestamp carried two `ProcessExec` rows, one from `exec_action` (full command line) and one
from the generic `ActionClassifier::classify` (bare `comm`). The denominator was inflated by
duplicate records, and the BPF stream itself had 18 unique EXECs, all with arguments.

The consequence is worse than duplication: the command-line rules iterate every action, so they
saw contradictory evidence for the same exec — a judgeable command line and an unjudgeable bare
name — and any count of EXEC-class actions was doubled.

The generic path now skips EXEC. One capture before/after: 36 → 24 ProcessExec, 50% → 100% with
arguments, 9 → 0 duplicate `(pid, timestamp)` groups.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"
ADR = ROOT / "docs" / "adr" / "0273-every-exec-was-recorded-twice.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_generic_path_skips_exec() -> None:
    source = _text(ROUTING)
    assert "let is_exec_event = event" in source
    assert "if !is_exec_event" in source


def test_exec_action_still_records_the_command_line() -> None:
    source = _text(ROUTING)
    assert "NormalizedArg::Command(command.clone())" in source


def test_adr_records_the_measured_before_and_after() -> None:
    text = _text(ADR)
    assert "36" in text and "24" in text
    assert "100%" in text


def test_adr_retracts_the_earlier_conclusion() -> None:
    text = _text(ADR)
    assert "那个结论是错的" in text
    assert "先确认分母没有重复" in text
