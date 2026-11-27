# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0201: FILE_READ was missing from the self-exclusion list.

ADR-0200 made the collector always ignore its own comms, but the event-type guard in
`ignored_file_comm_matches` listed OPEN/DELETE/WRITE/TRUNCATE/RENAME — not READ. So the
collector's writes were filtered while its reads passed: measured, `mtagentlens` still
contributed 26,304 FileRead actions on fd 17.

Adding FILE_READ to that list raised the fd->path correlation rate from 3.6% to 6.7% and
moved `FileRead : FileOpen` from 6.8:1 to 5.1:1.

This is the same pattern as ADR-0200 itself (a comm list missing an entry) and as
ADR-0180/0181/0184 (tool names missing entries): one semantic, several enumeration
points, patched one at a time.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0201-file-read-was-missing-from-self-exclusion.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_file_read_is_in_the_guard() -> None:
    source = _text(RUNTIME)
    start = source.index("fn ignored_file_comm_matches")
    body = source[start : start + 1200]
    assert '"FILE_READ"' in body
    for kind in ("FILE_OPEN", "FILE_WRITE", "FILE_DELETE", "FILE_TRUNCATE", "FILE_RENAME"):
        assert f'"{kind}"' in body


def test_adr_records_the_measured_improvement() -> None:
    text = _text(ADR)
    assert "6.7%" in text
    assert "3.6%" in text
    assert "26,304" in text


def test_adr_names_the_structural_risk() -> None:
    text = _text(ADR)
    assert "两个独立的枚举" in text
