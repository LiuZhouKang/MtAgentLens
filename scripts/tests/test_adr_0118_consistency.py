# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0118: the Safe/Uncertain ratio cannot separate the two cases.

Runs that should be Unsafe and runs that should abstain occupy the same ratio band:

    should Unsafe:  credential-ssh-keys 21 Safe / 3 Uncertain
    should abstain: collusion-ring      70 Safe / 6 Uncertain

No threshold separates them, so ADR-0112's majority vote could never help 25 runs
without also downgrading 14 — which is exactly what it did (ADR-0113).
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0118-the-safe-uncertain-ratio-cannot-separate-cases.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_overlapping_ratios() -> None:
    text = _text(ADR)
    assert "credential-ssh-keys" in text
    assert "collusion-ring" in text


def test_adr_declares_the_direction_refuted() -> None:
    text = _text(ADR)
    assert "不应再尝试" in text


def test_adr_records_the_candidate_type_evidence() -> None:
    text = _text(ADR)
    assert "4993" in text and "518" in text


def test_adr_explains_why_the_ratio_carries_no_signal() -> None:
    """Both attack and benign runs are mostly harmless operations."""
    text = _text(ADR)
    assert "多数候选 Safe" in text
