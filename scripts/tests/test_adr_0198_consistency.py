# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0198: fd->path correlation works (66.7%) but open events are scarce.

`GraphDeltaBuffer` now keeps `(pid, start_time_ns, fd) -> path`, recorded on `FILE_OPEN`
and resolved on `FILE_READ`/`FILE_WRITE`. Standard streams are excluded automatically
because they have no open event, which is the filter ADR-0197 asked for. No close events
are needed — ADR-0194's EBADF argument covers reuse.

Measured: 246 FileOpen, 29,431 FileRead, 164 correlations — 66.7% of the open ceiling,
with correct paths. But one process (pid 2056292) holds 28,776 FileRead and no FileOpen at
all, so the ceiling is set by how few open events survive, not by the correlation logic.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0198-fd-path-correlation-works-but-open-events-are-scarce.md"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_map_and_api_exist() -> None:
    source = _text(BUFFER)
    assert "fd_paths:" in source
    assert "pub fn record_fd_path" in source
    assert "pub fn path_for_fd" in source


def test_the_map_is_cleared_with_the_rest() -> None:
    source = _text(BUFFER)
    assert "self.fd_paths.clear();" in source


def test_routing_records_and_resolves() -> None:
    """Path attachment was suspended in ADR-0203 and restored in ADR-0204 once close
    events provided exact invalidation."""
    source = _text(ROUTING)
    assert "buffer.record_fd_path(" in source
    assert "buffer.path_for_fd(" in source
    assert "buffer.forget_fd(" in source


def test_the_record_happens_before_push_action() -> None:
    source = _text(ROUTING)
    # The lifecycle block must run before the file-operation action is pushed. ADR-0229
    # added an EXEC branch that pushes earlier in the function; exec carries no descriptor,
    # so the ordering that matters is record_fd_path vs the *guarded* push.
    record = source.index("buffer.record_fd_path(")
    guarded_push = source.index("buffer.push_action(action.clone())")
    assert record < guarded_push


def test_adr_records_the_measured_ratio() -> None:
    text = _text(ADR)
    assert "66.7%" in text
    assert "28,776" in text
