# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0220: container processes have host pids; they are untracked, not invisible.

ADR-0219 concluded container `cat` was "invisible to host BPF". That was too strong: pid
namespaces are nested, so a container process always has a host pid, and BPF works on host
pids.

The capture's process tree supports this. The container runtime (`2618513`) *is* tracked —
60 file actions — and `pasta`, `sh`, `bash` share it as parent, so they are tracked too. Only
`cat` is missing, which is exactly ADR-0218's chicken-and-egg: its EXEC event was lost, and
the self-heal that would adopt it only runs after a file operation has already been filtered.

So the blocker is a fixable tracking gap, not a product boundary.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0220-container-processes-have-host-pids-but-are-untracked.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_corrects_0219() -> None:
    text = _text(ADR)
    assert "修正 ADR-0219" in text
    assert "那是过强的结论" in text


def test_adr_records_the_container_runtime_is_tracked() -> None:
    text = _text(ADR)
    assert "2618513" in text
    assert "60 个文件 action" in text


def test_adr_keeps_the_chicken_and_egg_as_the_only_root_cause() -> None:
    text = _text(ADR)
    assert "唯一根因" in text


def test_adr_marks_the_structural_change_as_risky() -> None:
    text = _text(ADR)
    assert "结构性改动" in text
    assert "ADR-0172 的教训" in text
