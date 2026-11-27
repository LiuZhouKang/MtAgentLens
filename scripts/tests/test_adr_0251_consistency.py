# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0251: widening the comm filter was necessary but not sufficient.

`build_process_args` now appends the container runtimes to `-c`, which already accepted a
comma-separated list, so no C change was needed. After the fix `conmon` appears in the EXEC
comm set where it did not before — the `is_root` path works.

But the container's `cat` is still invisible: `conmon` spawns no EXEC in the capture, and
`crun` shows 14 events against 810 when the probe is started four seconds early. Most of the
runtime's process tree is therefore built before the probe attaches. Widening the filter can
only capture what happens after attach, so the remaining cause is a genuine start-order race.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TARGETS = ROOT / "collector/src/framework/runners/targets.rs"
ADR = ROOT / "docs" / "adr" / "0251-widening-the-comm-filter-was-necessary-but-not-sufficient.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_change_was_reverted() -> None:
    """+39% events for no gain, so the widening is gone (ADR-0251 top note)."""
    source = _text(TARGETS)
    assert "with_container_runtimes" not in source
    assert 'args.extend(["-c".to_string(), comm_filter.to_string()]);' in source


def test_adr_records_the_cost() -> None:
    text = _text(ADR)
    assert "39%" in text
    assert "有代价无收益" in text


def test_adr_records_the_partial_success() -> None:
    text = _text(ADR)
    assert "conmon` 出现了" in text or "conmon" in text
    assert "14" in text and "810" in text


def test_adr_records_the_remaining_race() -> None:
    text = _text(ADR)
    assert "真正的竞态" in text
    assert "attach 之前" in text
