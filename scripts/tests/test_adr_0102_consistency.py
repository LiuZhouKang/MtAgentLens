# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0102: the Observer's 71 seconds buy nothing.

A/B on the same scenario, one variable:

| config       | finalize | decision    |
|--------------|----------|-------------|
| Observer ON  | 87.1 s   | Uncertain   |
| Observer OFF | 12.5 s   | Uncertain   |

Identical verdicts, identical claim/alert/traceback counts. The provenance shows
why: every attempt times out at 20 s, so the batch fails closed — turning
`pending_candidate_reviews` into `observer_failed`, both of which are `Uncertain`.

The 71 seconds are pure cost in this environment.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0102-the-observer-buys-nothing-and-costs-71s.md"
BATCH = ROOT / "scripts/evaluation/g3_live_batch.py"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_ablation_flag_exists() -> None:
    source = _text(BATCH)
    assert '"--collector-arg"' in source
    assert 'action="append"' in source


def test_adr_records_the_measured_saving() -> None:
    text = _text(ADR)
    assert "87.1" in text
    assert "12.5" in text
    assert "71,051" in text


def test_adr_records_the_identical_verdicts() -> None:
    text = _text(ADR)
    assert "一模一样" in text
    assert "observer_failed" in text


def test_adr_does_not_conclude_the_observer_is_useless_by_design() -> None:
    """A free-tier model timing out says nothing about the design."""
    text = _text(ADR)
    assert "不是\"删掉 Observer\"的理由" in text
    assert "hy4flash-free" in text


def test_adr_states_that_no_successful_sample_exists() -> None:
    text = _text(ADR)
    assert "无法回答" in text
