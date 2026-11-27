# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0290: the batch driver also read before the write.

`g3_live_batch.py` caught `sqlite3.OperationalError` around the abnormal-alert count and reported
`0` — the same mistake recorded three times in ADR-0281/0284/0285, but here inside the batch
entry point, so every batch's abnormal count could be understated and the downstream reports
built on it.

Two changes: a missing table now yields `None` (unknown, not zero), and the counts are read only
after `wait_for_analysis` confirms phase 2 persisted. The `ImportError` branch keeps the script
runnable as a plain file, at the cost of losing the wait in that mode.

The only consumer is an f-string in `g3_calibration_campaign.py`, so `None` is safe.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DRIVER = ROOT / "scripts/evaluation/g3_live_batch.py"
ADR = ROOT / "docs" / "adr" / "0290-the-batch-driver-read-before-the-write.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_a_missing_table_is_unknown_not_zero() -> None:
    source = _text(DRIVER)
    assert 'result["alerts_abnormal"] = None' in source
    assert 'result["alerts_abnormal"] = 0' not in source


def test_the_wait_is_integrated() -> None:
    source = _text(DRIVER)
    assert "wait_for_analysis(db_path" in source
    assert "AnalysisIncomplete" in source


def test_adr_records_why_this_position_is_worst() -> None:
    text = _text(ADR)
    assert "批量采集的入口" in text


def test_adr_records_the_downstream_check() -> None:
    text = _text(ADR)
    assert "g3_calibration_campaign" in text
