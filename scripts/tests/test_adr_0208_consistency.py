# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0208: counting outstanding opens makes close safe.

ADR-0207's `forget_fd` removed unconditionally, so the ~193 closes belonging to
descriptors opened before capture erased mappings that were still valid — correlation
fell to 71.8%.

The map now stores `(path, outstanding_open_count)`; `record_fd_path` increments,
`forget_fd` decrements and only removes at zero, and `alias_fd` carries the path across.
With that guard the lifecycle block can live before the action guard, where `close` and
`dup2` actually reach it.

Measured across three scenarios: correlation 97.9% -> 91.2%, mis-association
33.3% -> 11.5% (a 65% reduction). 11.5% is still too high to trust for attribution.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0208-counting-outstanding-opens-makes-close-safe.md"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_map_counts_outstanding_opens() -> None:
    source = _text(BUFFER)
    assert "HashMap<(u32, u64, i32), (String, u32)>" in source


def test_forget_only_removes_at_zero() -> None:
    source = _text(BUFFER)
    start = source.index("pub fn forget_fd")
    body = source[start : start + 900]
    assert "saturating_sub(1)" in body
    assert "if entry.1 == 0" in body


def test_the_lifecycle_runs_before_the_action_guard() -> None:
    source = _text(ROUTING)
    lifecycle = source.index("buffer.record_fd_path(")
    # ADR-0273 added an `!is_exec_event` guard before the classifier, so the action guard is
    # now the second condition of that `if let` chain.
    guard = source.index("ActionClassifier::classify(")
    assert lifecycle < guard


def test_adr_records_the_improvement_and_the_remainder() -> None:
    text = _text(ADR)
    assert "11.5%" in text
    assert "33.3%" in text
    assert "仍不可用于归因" in text


def test_the_alias_count_is_one() -> None:
    """dup2's target is a new descriptor owing exactly one close."""
    source = _text(BUFFER)
    start = source.index("pub fn alias_fd")
    body = source[start : start + 1000]
    assert "(path, 1)" in body
