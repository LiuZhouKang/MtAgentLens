# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0247: host-side subprocess chains are fully captured.

ADR-0219/0220/0225 recorded that a containerised `run_shell`'s `cat` never appeared in
`process_events` and its file operations were invisible. That raised a question nobody had
answered: is that specific to containers, or do all `sh -> cat` chains lose the child?

Measured on the host: `bash -c 'cat /etc/hostname'` yields a complete chain from `cat` —
EXEC 1, FILE_OPEN 5, FILE_READ 5, FILE_CLOSE 6, EXIT 1 — and the `/etc/hostname` open is
attributed to `comm=cat`. So the gap is container-specific and the host-side numbers stand.

Caveat the ADR keeps: this measured the raw BPF stream, while ADR-0219's observation came
from collector-persisted `process_events`. Whether the collector keeps what BPF captures is a
separate layer, untested here.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0247-host-side-subprocess-chains-are-fully-captured.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_chain() -> None:
    text = _text(ADR)
    assert "FILE_READ` | **5**" in text
    assert "EXIT` | **1**" in text


def test_adr_scopes_the_gap_to_containers() -> None:
    text = _text(ADR)
    assert "容器特有" in text
    assert "宿主侧** | **完整**" in text or "**完整**" in text


def test_adr_keeps_the_bpf_vs_persistence_distinction() -> None:
    """The measured stream is BPF raw output; ADR-0219 observed collector persistence."""
    text = _text(ADR)
    assert "BPF 采到" in text
    assert "不等于" in text
