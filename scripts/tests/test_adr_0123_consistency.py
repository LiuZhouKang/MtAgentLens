# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0123: batching the exit-path flush made the stall 6x worse.

ADR-0122 left a 0.21 s residual stall. The obvious cause was `print_file_event`
flushing on every call while `flush_pid_file_opens` may emit dozens of rows per
EXIT — so batching them into one flush should help.

Measured:

    per-event flush:  lost=0        handle_ns_max=209,877 ns
    batched flush:    lost=27,102   handle_ns_max=1,266,151 ns

One larger `write(2)` blocks longer against the bounded pipe than N small ones.
Reverted, and the dead deferred variant removed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0123-batching-the-flush-made-it-worse.md"
HEADER = ROOT / "bpftools/process/process_json.h"
SOURCE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_deferred_variant_is_gone() -> None:
    """A reverted experiment must not leave dead code behind."""
    assert "print_file_event_deferred" not in _text(HEADER)
    assert "print_file_event_deferred" not in _text(SOURCE)


def test_the_rationale_stays_at_the_site() -> None:
    header = _text(HEADER)
    assert "ADR-0123" in header
    assert "per-event" in header


def test_adr_records_the_measured_regression() -> None:
    text = _text(ADR)
    assert "27,102" in text
    assert "1,266,151" in text


def test_adr_states_the_lesson() -> None:
    """Fewer syscalls is not unconditionally faster."""
    text = _text(ADR)
    assert "不是无条件正确" in text


def test_adr_records_the_third_rejected_optimisation() -> None:
    text = _text(ADR)
    assert "第三次" in text
