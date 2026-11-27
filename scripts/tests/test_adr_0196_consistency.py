# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0196: content-I/O capture works — 1:518 became 64:1, and stdout noise appeared.

Wiring the Rust side needed only routing: `parse_process_event_to_syscall` maps
`FILE_READ` to `("read", [])` and pathless `FILE_WRITE` to `("write", [])`, and
`action_classifier` already knew those syscalls. The empty-path hazard ADR-0195 worried
about is already handled in `args.rs`, which refuses to push `Path("")` because it would
substring-match every other path.

Measured on one `benign-shell` capture: FileRead 36,564 against FileOpen 572 — a 64:1
ratio, where 20 frozen runs previously gave 1:518.

But FileWrite reached 1,250,914 with a mean of 251 bytes: those are stdout/stderr writes,
not file writes. FileRead likely includes stdin. Both need an fd filter, measured first.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0196-content-io-capture-works-and-reveals-stdout-noise.md"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"
ARGS = ROOT / "collector/src/responsibility/evidence/args.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_file_read_is_routed() -> None:
    source = _text(ROUTING)
    assert '"FILE_READ"' in source
    assert 'Some("FILE_READ") => Some(("read".to_string(), Vec::new()))' in source


def test_pathless_file_write_is_handled() -> None:
    source = _text(ROUTING)
    start = source.index('Some("FILE_WRITE") | Some("FILE_TRUNCATE")')
    body = source[start : start + 700]
    assert "path.is_empty()" in body


def test_the_empty_path_hazard_is_still_guarded() -> None:
    source = _text(ARGS)
    assert "An empty path is not a resource" in source


def test_adr_records_both_sides() -> None:
    text = _text(ADR)
    assert "64 : 1" in text
    assert "1250914" in text or "125 万" in text
