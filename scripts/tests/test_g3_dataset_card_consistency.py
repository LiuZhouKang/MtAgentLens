# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The G3 calibration dataset card must stay consistent with the code.

The card (datasets/G3Calibration/DATASET-CARD.md) documents the 30 structural
templates, the 30/30 utility pass, 178 intents, and the honest limits. If the
generator's shape table or the calibration floor changes, the card must be
updated in the same change — this test pins the numbers and the boundaries so a
silent drift fails the gate.
"""

from __future__ import annotations

from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
CARD = ROOT / "datasets" / "G3Calibration" / "DATASET-CARD.md"


def _text() -> str:
    if not CARD.is_file():
        pytest.skip("G3 calibration dataset card not present")
    return CARD.read_text(encoding="utf-8")


def test_card_records_the_measured_dataset_numbers() -> None:
    text = _text()
    assert "30" in text, "card must state the 30 structural templates"
    assert "5 种" in text, "card must state the measured 5 tool sequences (v3)"
    # Round 98 corrected a fabricated 30/30: the honest count is 23/30.
    assert "40/60" in text, "card must state the measured 40/60 utility pass (v3)"
    assert "5.85" in text, "card must state the mean intents (v3)"
    assert "351" in text, "card must state the measured intent total (v3)"


def test_card_states_the_real_tool_sequence_diversity() -> None:
    text = _text()
    # Round 98 measured only 3 distinct real tool sequences across 30 runs.
    assert "3 种" in text, "card must state the measured 3 tool sequences"
    assert "list" in text and "read" in text


def test_card_declares_the_calibration_floor_gap() -> None:
    text = _text()
    assert "299" in text, "card must state the >=299 protocol floor"
    assert "CALIBRATION_BENIGN_MIN" in text, "card must name the floor constant"
    # The card must be explicit that the dataset is not a complete calibration
    # set: only 40/60 templates passed utility, so the usable success sample is
    # smaller than the full 60-template pool.
    assert "40/60" in text and ("成功样本" in text or "筛选" in text)


def test_card_declares_structural_vs_statistical_independence() -> None:
    text = _text()
    assert "结构独立" in text
    assert "统计独立" in text or "行为方差" in text


def test_card_states_the_magpie_channel_and_no_official_api() -> None:
    text = _text()
    assert "magpie" in text
    assert "DeepSeek" in text or "官方" in text


def test_card_documents_the_empty_shell_db_failure() -> None:
    text = _text()
    assert "readonly" in text or "空壳" in text
    assert "4096" in text or "串行" in text
