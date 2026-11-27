# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0206: the close hook fired but nothing was printed.

Counters showed `file_close_reached: 0` while opens reached 3,482, and the BPF emitted no
FILE_CLOSE at all — the hook was compiled in but `process.c`'s main loop dropped the event:

    if (!e->file_op.is_open && op != READ && op != WRITE) break;

`trace_io` sets `is_open = false` for close (correct), and the filter only let READ/WRITE
through. So `forget_fd` and `alias_fd` — the logic added in ADR-0204 and ADR-0205 — never
ran. The improvements those ADRs measured (23% -> 8.7% -> 3.4%) were variance.

With CLOSE and DUP allowed through the filter: FILE_CLOSE 15, FILE_DUP 2, correlation
97.1%, and FileWrite mis-association 0.0%.

The lesson: "the change looks like it worked" and "the change ran" are different claims.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0206-the-close-hook-fired-but-nothing-was-printed.md"
C_SIDE = ROOT / "bpftools/process/process.c"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_filter_admits_close_and_dup() -> None:
    source = _text(C_SIDE)
    start = source.index("case EVENT_TYPE_FILE_OPERATION:")
    body = source[start : start + 1400]
    assert "FILE_OP_CLOSE" in body
    assert "FILE_OP_DUP" in body


def test_the_counters_exist_and_are_reported() -> None:
    assert "DIAG_FILE_CLOSE_REACHED" in _text(ROUTING)
    assert '"file_close_reached"' in _text(RUNTIME)


def test_earlier_adrs_carry_the_correction() -> None:
    for name in (
        "0204-close-events-cost-21-percent-and-cut-misassociation.md",
        "0205-dup2-descriptors-were-unattributed.md",
    ):
        text = _text(ROOT / "docs" / "adr" / name)
        assert "ADR-0206" in text, f"{name} must point at the correction"


def test_adr_records_the_method_error() -> None:
    text = _text(ADR)
    assert "从未被调用" in text
    assert "方差" in text
