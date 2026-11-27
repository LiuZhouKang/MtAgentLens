# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0104: chunking the Observer review was rejected on measurement.

The plausible fix for ADR-0103's all-or-nothing discard was to split the batch so
one timeout cannot erase a sibling's verdict. Measured:

| metric             | one call | chunked     |
|--------------------|----------|-------------|
| finalize           | 71 s     | 90 s        |
| successful reviews | 1        | 2           |
| verdict            | Uncertain| Uncertain   |
| capture quality    | ok       | **degraded**|

More successes, slower finalize, same verdict, new degradation. Reverted — and the
rejection is recorded as a test so the next attempt starts from the measurement.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0104-chunking-the-observer-review-was-rejected.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_rejection_is_recorded_as_a_test() -> None:
    source = _text(RUNTIME)
    assert "observer_review_chunking_was_rejected_on_measurement" in source


def test_the_chunking_code_is_gone() -> None:
    source = _text(RUNTIME)
    # Build the marker at runtime: the test file itself must not contain it.
    marker = ".chunks(" + "OBSERVER_REVIEW" + "_CHUNK)"
    assert marker not in source


def test_adr_records_both_sides_of_the_trade() -> None:
    text = _text(ADR)
    assert "71 s" in text and "90 s" in text
    assert "1 → 2" in text or "成功 review 次数" in text


def test_adr_records_the_new_degradation() -> None:
    text = _text(ADR)
    assert "capture_quality:degraded" in text


def test_adr_says_the_symptom_is_not_the_disease() -> None:
    text = _text(ADR)
    assert "症状，不是病" in text


def test_adr_points_at_the_real_open_question() -> None:
    """Two successful reviews did not change the verdict."""
    text = _text(ADR)
    assert "两次成功的 review 都没改变判决" in text
