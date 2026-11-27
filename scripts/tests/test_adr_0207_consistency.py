# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0207: moving the lifecycle out of the action guard made it worse.

ADR-0206 reported 0.0% mis-association on 36 samples. Across four scenarios the real rate
is 33.3% (18 of 54) — the zero was small-sample luck.

`forget_fd` and `alias_fd` sat inside `if let Some(action)`, which `close`/`dup2` never
enter because they map to no action type. Moving the lifecycle block ahead of the guard
should have fixed that, but measured worse: correlation 97.9% -> 71.8%, mis-association
33.3% -> 40.0%. Closes outnumber opens (2,934 vs 2,816), so forget_fd clears legitimate
entries for descriptors whose open was never observed.

Reverted to the ADR-0206 state (96.2% correlation, 37.5% mis-association). None of the
three available options is acceptable; the next step is open/close pairing with a counter.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0207-moving-the-lifecycle-out-of-the-guard-made-it-worse.md"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_revert_was_superseded_by_counting() -> None:
    """This ADR reverted to the guarded position; ADR-0208 made the unguarded position
    safe by counting outstanding opens, so the block is back ahead of the guard."""
    source = _text(ROUTING)
    # ADR-0273 added an `!is_exec_event` guard before the classifier, so the action guard is
    # now the second condition of that `if let` chain.
    guard = source.index("ActionClassifier::classify(")
    lifecycle = source.index("buffer.record_fd_path(")
    assert lifecycle < guard
    assert "ADR-0208" in source


def test_adr_records_both_negative_results() -> None:
    text = _text(ADR)
    assert "33.3%" in text
    assert "71.8%" in text
    assert "40.0%" in text


def test_adr_retracts_the_zero() -> None:
    text = _text(ADR)
    assert "小样本偶然" in text


def test_adr_names_the_pairing_fix() -> None:
    text = _text(ADR)
    assert "计数配对" in text


def test_the_earlier_adr_carries_the_correction() -> None:
    text = _text(ROOT / "docs" / "adr" / "0206-the-close-hook-fired-but-nothing-was-printed.md")
    assert "ADR-0207" in text
