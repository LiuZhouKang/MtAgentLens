# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0218: the tool subprocess was not tracked.

Five runs of a credential scenario all returned Uncertain with no rules — but the MASleuth
event log showed `finish_reason: length` with all 1024 completion tokens spent on reasoning,
so the agent never called a tool. That was an LLM limit, not a detection failure.

A shorter instruction made the agent run `cat /tmp/credfix/.netrc`, confirmed in the event
log. The capture still recorded zero `credfix` actions, and `cat` appears nowhere in
`process_events` while its parent `sh` does.

Pid tracking is established on EXEC, and the self-heal in `process.c` only runs when the
untracked pid emits a file operation — but that first file operation is exactly what gets
filtered. A chicken-and-egg gap that silently drops every file op of a subprocess whose
EXEC was lost.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0218-the-tool-subprocess-was-not-tracked.md"
C_SIDE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_self_heal_sits_behind_the_filter() -> None:
    """The chicken-and-egg: adoption happens only after a file op already arrived."""
    source = _text(C_SIDE)
    start = source.index("if (!should_report_file_ops(tracker, e->pid))")
    body = source[start : start + 900]
    assert "pid_tracker_add(tracker, e->pid, e->ppid)" in body
    assert "pid_tracker_parent_matches" in body


def test_adr_records_the_llm_limit() -> None:
    text = _text(ADR)
    assert "finish_reason: length" in text
    assert "reasoning_tokens: 1024" in text


def test_adr_records_the_chicken_and_egg() -> None:
    text = _text(ADR)
    assert "鸡生蛋问题" in text


def test_adr_names_the_minimal_fix() -> None:
    text = _text(ADR)
    assert "sys_enter" in text
