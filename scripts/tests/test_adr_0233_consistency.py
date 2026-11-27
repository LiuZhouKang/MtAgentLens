# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0233: exec and exit describe different processes.

ADR-0232 made exit codes reachable, then pid pairing to exec matched only 36%. Two causes:
the two actions carried different clocks (`ProcessExec` wall time, `ProcessExit` boot time),
and — after fixing that — their pids do not overlap at all.

The second is not a defect: `ProcessExec` records the `sh -c ...` shell that `run_shell`
started, while `ProcessExit` records that shell's children (`cat`, `sleep`) as they finish.
Different layers, so the pids never match.

That makes pid pairing semantically impossible. Parent-pid association is the remaining
option and is unverified.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0233-exec-and-exit-describe-different-processes.md"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_clock_fix_is_in_place() -> None:
    source = _text(ROUTING)
    start = source.index("fn exit_action(event: &Event)")
    body = source[start : start + 1200]
    assert "get_boot_time_ns()" in body
    assert "saturating_add(boot_ns)" in body


def test_adr_records_both_causes() -> None:
    text = _text(ADR)
    assert "36%" in text
    assert "22%" in text


def test_adr_records_the_layer_difference() -> None:
    text = _text(ADR)
    assert "描述不同层次的进程" in text


def test_adr_corrects_the_previous_overclaim() -> None:
    text = _text(ADR)
    assert "说法过强" in text
