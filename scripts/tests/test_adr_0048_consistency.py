# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0048: `record` must own its shutdown deadline.

Root cause (measured 2026-11-23): captures are started as
`sudo -A env … mtagentlens record`. `kill -INT` goes to sudo, which does not
forward it to the traced child, so `RUNTIME_SHUTDOWN` never flipped, `process()`'s
shutdown branch never ran, and **Phase 2 never executed** — every capture ended
without a `frozen-analysis` checkpoint and `runs.final_decision` stayed NULL.

`--duration-s` makes the process hold its own deadline and take the same
graceful path SIGINT would have taken.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0048-record-owns-its-shutdown-deadline.md"
MAIN = ROOT / "collector/src/main.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_sudo_signal_root_cause() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # The root cause must be named, or a reader would re-blame load.
    assert "sudo" in text
    assert "RUNTIME_SHUTDOWN" in text
    assert "frozen-analysis" in text
    # And the earlier wrong attribution must be retracted explicitly.
    assert "撤回" in text or "错误归因" in text
    # The unclosed performance question must stay public.
    assert "未闭合" in text


def test_record_exposes_a_duration_flag() -> None:
    source = _text(MAIN)
    assert 'duration_s: u64' in source
    assert '#[arg(long, default_value = "0")]' in source
    # The flag must live on the Record variant, not a neighbour.
    rec = source.index("Record {")
    nxt = source.index("    System {", rec)
    block = source[rec:nxt]
    assert "duration_s: u64" in block, "duration_s must belong to Record"


def test_duration_sets_the_same_shutdown_flag_as_sigint() -> None:
    """One shutdown path, not two: the deadline must reuse RUNTIME_SHUTDOWN."""
    source = _text(MAIN)
    start = source.index("duration_s")
    # find the spawn block that consumes it
    block_start = source.index("if *duration_s > 0", start)
    block = source[block_start : block_start + 900]
    assert "RUNTIME_SHUTDOWN" in block, (
        "the deadline must take the same graceful path as SIGINT"
    )
    assert "sleep" in block
    assert "std::sync::atomic::Ordering::Relaxed" in block


def test_default_keeps_the_previous_behaviour() -> None:
    """0 must mean "unchanged": no deadline, external signal still governs."""
    source = _text(MAIN)
    assert '#[arg(long, default_value = "0")]' in source
    assert "if *duration_s > 0" in source, (
        "a zero duration must skip the deadline entirely"
    )
