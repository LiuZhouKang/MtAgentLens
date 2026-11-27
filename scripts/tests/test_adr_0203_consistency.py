# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0203: fd reuse makes "the latest open" the wrong answer.

After self-exclusion (ADR-0202) only 95 FileWrite actions remained, and spot-checking
them showed writes attributed to `/proc/*/stat`, `/proc/*/statm`, `/proc/*/status` — files
that cannot be written.

`record_fd_path` overwrites on every open, and one pid reopened fd 4 three times within
700 microseconds. So when a write is processed the map holds the most recent open, which
may not be the open that write used.

ADR-0194 argued no close events were needed because a read on a closed descriptor returns
EBADF. That covers the window between close and the next open, but not "open A, write A,
close, open B on the same number" when processing order differs.

This contradicts ADR-0202 §5's claim that content-read capture is now usable; the
mis-association rate must be measured before that claim stands.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0203-fd-reuse-makes-the-latest-open-wrong.md"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_conservative_fix_was_superseded() -> None:
    """ADR-0203 stopped attaching the path; ADR-0204 restored it after close events
    provided exact invalidation. The ADR stays as the record of the measurement."""
    source = _text(ROOT / "collector/src/responsibility/runtime/routing.rs")
    assert "buffer.path_for_fd(" in source
    # ADR-0209 added a read-only guard around the push; the resolution remains.
    assert "is_certainly_read_only_path" in source


def test_adr_records_the_read_only_targets() -> None:
    text = _text(ADR)
    assert "/proc/*/stat" in text
    assert "不可能被写入" in text


def test_adr_records_the_0194_gap() -> None:
    text = _text(ADR)
    assert "论证有漏洞" in text


def test_adr_retracts_the_too_optimistic_claim() -> None:
    text = _text(ADR)
    assert "过于乐观" in text
