# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0229: EXEC events now produce actions carrying the command line.

ADR-0228 found the command line was captured (`full_command`, read from the raw argv block)
but never inspected: it fed agent identity resolution and nothing else. `execve` syscall
events cannot supply arguments (their args are user pointers), and the EXEC event was routed
to Signals, producing no action.

`exec_action` now builds a ProcessExec action from the EXEC event with
`NormalizedArg::Command(full_command)`. Measured on the credential scenario: ProcessExec
actions rose from 20-30 to 64, and one carries
`[{"Command":"/bin/sh -c cat /tmp/credfix/.netrc "},{"Path":"/bin/sh"}]` — the container's
`run_shell` command, which ADR-0225 called unobservable.

The workaround: container `cat` file operations are invisible, but `bash`/`sh` EXEC events
are visible, so the command can be judged from the shell invocation without solving
container visibility.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0229-exec-events-now-produce-actions-with-the-command-line.md"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_action_builder_exists() -> None:
    source = _text(ROUTING)
    assert "fn exec_action(event: &Event) -> Option<Action>" in source
    assert "NormalizedArg::Command(" in source


def test_exec_pushes_the_action_before_consuming_info() -> None:
    source = _text(ROUTING)
    start = source.index('Some("EXEC") => {')
    body = source[start : start + 900]
    push = body.index("buffer.push_action(action)")
    observe = body.index("signal_graph.observe_exec(")
    assert push < observe, "the action must be built before observe_exec consumes info"


def test_adr_records_the_measured_result() -> None:
    text = _text(ADR)
    assert "credfix/.netrc" in text
    assert "64" in text


def test_adr_keeps_the_duplicate_counting_risk_open() -> None:
    text = _text(ADR)
    assert "是否重复计数" in text
