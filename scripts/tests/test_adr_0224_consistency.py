# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0224: ADR-0218's chicken-and-egg was a misreading.

ADR-0218 claimed the self-heal only fires after a file operation has already been filtered,
so a process whose EXEC was lost could never be adopted. Re-reading `process.c` shows the
order is: check untracked -> adopt -> re-check -> break only if still untracked. The first
file operation is therefore what triggers adoption, and it is then allowed through.

The real observation stands — `cat` produced no actions while its parent `bash` produced
one — but the explanation is event sparsity in a short-lived process (cat of a 54-byte file
runs in under a millisecond), not a tracking deadlock.

This matters because ADR-0219 and ADR-0220 both rest on the misreading.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0224-the-chicken-and-egg-was-a-misreading.md"
C_SIDE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_adoption_precedes_the_break() -> None:
    source = _text(C_SIDE)
    start = source.index("if (!should_report_file_ops(tracker, e->pid)) {")
    body = source[start : start + 700]
    adopt = body.index("pid_tracker_add(tracker, e->pid, e->ppid)")
    recheck = body.index("if (!should_report_file_ops(tracker, e->pid)) {", 10)
    assert adopt < recheck, "adoption must precede the re-check that may break"


def test_adr_records_the_misreading() -> None:
    text = _text(ADR)
    assert "不存在鸡生蛋" in text
    assert "读了一半就下结论" in text


def test_adr_flags_the_downstream_damage() -> None:
    text = _text(ADR)
    assert "0219/0220 的结论都需要重新审视" in text
