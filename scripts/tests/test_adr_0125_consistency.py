# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0125: fd-to-path tracking is the prerequisite for content-read capture.

ADR-0124 established the gap (FileOpen 190,328 vs FileRead 367) and measured that
read+pread is 45% of openat — affordable. The blocker is not frequency, it is
attribution: `read(2)` names a file descriptor, and the probe keeps no fd→path map.

So before hooking read/write, the probe must remember which path each open
returned. This ADR adds that map and the exit-side population, which is the piece
every later read/write hook depends on.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0125-fd-to-path-map-is-the-prerequisite.md"
BPF = ROOT / "bpftools/process/process.bpf.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_map_was_reverted() -> None:
    """ADR-0126: 4 of 5 captures dropped events with the map in place."""
    source = _text(BPF)
    assert "} fd_path SEC" not in source, "the map must be gone"
    assert "bpf_map_update_elem(&fd_path" not in source
    assert "ADR-0126" in source, "the measurement must stay recorded at the site"


def test_adr_records_why_frequency_was_not_the_blocker() -> None:
    text = _text(ADR)
    assert "45%" in text
    assert "归属" in text or "attribution" in text


def test_adr_states_the_key_scope() -> None:
    """fd numbers are per-process, so the key must include the pid."""
    text = _text(ADR)
    assert "pid" in text
