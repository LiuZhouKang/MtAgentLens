# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0193: the fd was captured but never emitted — and header edits did not rebuild.

`process.bpf.c` records the descriptor an `open` returned, but `process_json.h` never
printed it, so fd was lost from the event stream. That is why ADR-0125's kernel-side
fd->path map looked necessary: without fd in the events, user-space (pid, fd)
correlation is impossible.

A second defect hid the first fix: `bpftools/Makefile` listed `$(1)/$(1).h` as a
dependency, which matches `process/process.h` but not `process/process_json.h`. Editing
the latter rebuilt nothing, so the change silently never reached the binary.

Both are fixed; a FILE_OPEN event now carries `"fd":3` matching `"syscall_ret":3`.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0193-the-fd-was-captured-but-never-emitted.md"
JSON_H = ROOT / "bpftools/process/process_json.h"
MAKEFILE = ROOT / "bpftools/Makefile"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_fd_is_emitted() -> None:
    source = _text(JSON_H)
    assert 'printf(",\\"fd\\":%d", e->file_op.fd);' in source


def test_the_fd_is_emitted_once() -> None:
    source = _text(JSON_H)
    assert source.count('e->file_op.fd') == 1, "a duplicate emission would break the JSON"


def test_the_makefile_depends_on_sibling_headers() -> None:
    source = _text(MAKEFILE)
    # Only the rule line matters; the comment above it quotes the old form.
    rule = next(
        line for line in source.splitlines() if line.startswith("$(OUTPUT)/$(1).o:")
    )
    assert "$(wildcard $(1)/*.h include/*.h)" in rule
    assert "$(1)/$(1).h" not in rule


def test_adr_records_both_defects() -> None:
    text = _text(ADR)
    assert "process_json.h" in text
    assert "静默丢失" in text
