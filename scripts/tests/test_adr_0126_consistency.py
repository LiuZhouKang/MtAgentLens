# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0126: the fd->path map was reverted, and ADR-0122's "zero drops" was variance.

Two findings:

1. Populating an fd->path map on every successful open dropped events in 4 of 5
   captures (0 / 4,574 / 7,122 / 22,044 / 19,955). At ~5k events/s the extra map
   write per open is enough to refill the ringbuf.

2. After reverting, 7 captures gave `[19800, 0, 0, 0, 0, 0, 23249]` — 2 of 7 still
   dropped. So ADR-0122's "completely eliminated" was a single-sample coincidence;
   the real effect is a frequency reduction (from nearly-always to ~30%).

Consequence: content read/write capture is not feasible at the current ringbuf
headroom, because even one map write per open is unaffordable.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0126-fd-path-map-reverted-and-the-drop-fix-is-partial.md"
ADR_0122 = ROOT / "docs" / "adr" / "0122-flush-on-exit-is-two-linear-scans.md"
BPF = ROOT / "bpftools/process/process.bpf.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_map_is_gone_from_the_probe() -> None:
    source = _text(BPF)
    assert "} fd_path SEC" not in source
    assert "bpf_map_update_elem(&fd_path" not in source


def test_the_site_records_why() -> None:
    assert "ADR-0126" in _text(BPF)


def test_adr_records_both_samples() -> None:
    text = _text(ADR)
    assert "4/5" in text or "4 of 5" in text
    assert "2/7" in text


def test_adr_0122_carries_the_correction() -> None:
    """A wrong conclusion must be corrected where it was stated."""
    text = _text(ADR_0122)
    assert "结论更正" in text
    assert "2/7" in text


def test_adr_concludes_content_capture_is_infeasible_for_now() -> None:
    text = _text(ADR)
    assert "不可行" in text
