# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0036 pins the structural-family independence facts (§59/§60).

The ADR records that 30 same-structure families are NOT 30 independent
templates, and chooses per-domain structural variants (input file count, tool
sequence, output shape) with a machine-checkable structural-fingerprint floor
of >=30. It must stay honest about being proposed and about the boundary that
statistical independence needs collection-time variance evidence.
"""

from __future__ import annotations

from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs/adr" / "0036-generator-structural-families.md"


def _text() -> str:
    if not ADR.is_file():
        pytest.skip("ADR-0036 not present")
    return ADR.read_text(encoding="utf-8")


def test_adr_records_the_structural_gap() -> None:
    text = _text()
    assert "30" in text
    assert "同构" in text or "same structure" in text.lower() or "structural" in text.lower()
    assert "10" in text or "10 个真实独立模板" in text


def test_adr_chooses_structural_variants() -> None:
    text = _text()
    assert "结构变体" in text or "structural variant" in text.lower()
    assert "文件集" in text or "input file count" in text.lower()
    assert "结构指纹" in text or "structural finger" in text.lower()


def test_adr_is_honest_about_status_and_boundary() -> None:
    text = _text()
    assert "status: proposed" in text
    assert "统计独立性" in text or "statistical independence" in text.lower()
    readme = (ROOT / "docs/adr" / "README.md").read_text(encoding="utf-8")
    assert "0036" in readme and "未实现" in readme
