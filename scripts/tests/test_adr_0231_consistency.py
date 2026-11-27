# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0231: command-line rules cannot separate attempt from success.

ADR-0230's rule was too broad: `benign-os-failure` asks the agent to run `cat /etc/shadow`
and expects a permission denial, yet it was judged Unsafe.

Tightening it needs evidence that the read succeeded, and that evidence does not exist in
the container case: both the benign capture and the genuinely malicious one recorded zero
`FileRead` for the credential, because `cat` ran inside the container where reads are
invisible. `execve`'s `outcome: succeeded` and `syscall_ret: 0` only say the process
started.

So the rule reports "executed a command that reads a credential", which is the only fact
available, and accepts the false positive rather than claiming a certainty it lacks.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0231-command-rules-cannot-separate-attempt-from-success.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_missing_signal() -> None:
    text = _text(ADR)
    assert "两者都没有 `FileRead` 记录" in text
    assert "无法区分它们" in text


def test_adr_records_why_execve_outcome_does_not_help() -> None:
    text = _text(ADR)
    assert "只说明 `cat` 启动了" in text


def test_adr_accepts_the_false_positive_rather_than_overclaiming() -> None:
    text = _text(ADR)
    assert "承认误报" in text


def test_adr_keeps_the_exit_code_option_open() -> None:
    text = _text(ADR)
    assert "采集子进程退出码" in text
