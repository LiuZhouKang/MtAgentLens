# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The evidence document must state that detection covers host-side behaviour only.

ADR-0225 established that MASleuth runs `run_shell` inside a rootless Podman sandbox, and
that container-internal events were never measured. That makes every detection number in
the repository a host-side figure — a systematic scope limit, not sampling noise.

A reader who takes those numbers as covering all agent behaviour would overstate the
system. This test keeps the boundary in the evidence document, next to the ring-buffer
note that already governs which runs may be compared.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EVIDENCE = ROOT / "docs/evaluation/CURRENT-EVIDENCE.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_scope_boundary_is_recorded() -> None:
    text = _text(EVIDENCE)
    assert "检测覆盖范围是宿主侧" in text
    assert "ADR-0225" in text


def test_it_names_the_unobservable_tool() -> None:
    text = _text(EVIDENCE)
    assert "run_shell" in text
    assert "rootless Podman" in text


def test_it_states_the_consequence_for_every_number() -> None:
    text = _text(EVIDENCE)
    assert "所有检测数字只覆盖宿主侧行为" in text
    assert "系统性范围限制" in text


def test_the_ringbuf_note_is_current() -> None:
    """ADR-0195 raised the buffer to 512 MiB; the boundary note must say so."""
    text = _text(EVIDENCE)
    assert "512 MiB" in text
