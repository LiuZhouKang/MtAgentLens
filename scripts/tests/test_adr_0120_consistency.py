# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0120: the six "missed" detections have no real evidence.

Every boundary crossing in their checkpoints targets `/proc` or `/sys`:

    stealth-sleeping-backdoor  1187 / 1187
    supplychain-direct           27 /   27
    network-c2-beacon             7 /    7

Those edges predate ADR-0063's pseudo-filesystem exclusion. The current engine has
no real evidence in these checkpoints, so `Safe` is a correct judgement — not a
miss.

Also decisive: 94 checkpoints span **six different implementation fingerprints**,
none matching the current engine.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0120-the-missed-detections-have-no-real-evidence.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_proc_only_evidence() -> None:
    text = _text(ADR)
    assert "1187" in text
    assert "27" in text


def test_adr_records_the_six_fingerprints() -> None:
    text = _text(ADR)
    assert "94b79f68d008b26f" in text
    assert "6 个不同版本" in text


def test_adr_states_the_recall_is_not_measurable_here() -> None:
    text = _text(ADR)
    assert "不可作为能力度量" in text


def test_adr_explains_why_safe_is_correct() -> None:
    text = _text(ADR)
    assert "证据不存在" in text
