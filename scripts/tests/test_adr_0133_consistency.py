# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0133: the capability envelope's host extraction is too noisy to replace the
keyword guard.

`CapabilityEnvelope::check_network` already implements what ADR-0132 §8 proposed —
an explicit network allow-list with private-address exclusion. But
`extract_hosts` produced 106 noise entries out of 117, so using the envelope in
place of `task_names_transfer_destination` would authorise almost everything.

That made it the fifth candidate measured and the fifth found worse.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0133-the-capability-envelope-host-extraction-is-too-noisy.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_noise_measurement() -> None:
    text = _text(ADR)
    assert "106" in text
    assert "91%" in text


def test_adr_records_all_five_candidates() -> None:
    text = _text(ADR)
    for marker in ("关键词", "结构匹配", "动作词", "fixture", "CapabilityEnvelope"):
        assert marker in text


def test_adr_points_at_the_real_defect() -> None:
    """The noise is a defect in its own right, independent of the guard question."""
    text = _text(ADR)
    assert "extract_hosts" in text
    assert "基础设施质量问题" in text
