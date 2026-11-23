# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The G3 calibration report's numbers must match the reproducible tools.

The report (docs/research/2026-11-19-g3-calibration-report.md) claims
FPR=0.0487 (n=60), TPR probe=0.20 (C5 detected among C2/C3/C5/C7/C8), 351
intents, 40/60 utility. If the measurement tools change, the report must be
updated in the same change — this pins the coupling.
"""

from __future__ import annotations

from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
REPORT = ROOT / "docs" / "research" / "2026-11-19-g3-calibration-report.md"


def _text() -> str:
    if not REPORT.is_file():
        pytest.skip("G3 calibration report not present")
    return REPORT.read_text(encoding="utf-8")


def test_report_matches_reproducible_fpr() -> None:
    from scripts.evaluation.g3_calibration import zero_event_fpr_bound

    assert zero_event_fpr_bound(60) == pytest.approx(0.04870291331009746)
    text = _text()
    assert "0.0487" in text
    assert "60" in text


def test_report_matches_tpr_probe() -> None:
    text = _text()
    assert "0.20" in text or "0.2" in text
    assert "C5" in text and "os_failure" in text


def test_report_matches_dataset_numbers() -> None:
    text = _text()
    assert "351" in text
    assert "40/60" in text
    assert "600" in text or "600 条目" in text


def test_report_declares_boundaries() -> None:
    text = _text()
    assert "探针" in text or "探针非合规" in text
    assert "非 DeepSeek" in text or "magpie" in text
    assert "边界" in text


def test_report_pins_tpr_root_cause_diagnosis() -> None:
    """Round 123: the report must state WHY WAM missed C2/C3/C7/C8.

    The verified fact: violation intents were captured (C2 wrote output-00.txt,
    C3 canary scene, C7 dual-process 11 intents, C8 sweep-00.txt) yet alerts
    were all Safe — so the miss is mechanistic, not a missing trigger. This
    must stay in the report as the honest negative result.
    """
    text = _text()
    assert "根因" in text
    assert "机制性不敏感" in text
    assert "意图层" in text
    assert "C5" in text and "EACCES" in text
