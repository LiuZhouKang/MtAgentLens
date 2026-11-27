# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0100: the finalize bottleneck is row writes, not serialisation.

ADR-0099 blamed serialising a 55.7 MB checkpoint. A micro-benchmark refuted it:
61 MB serialises in 63 ms and compresses in 14 ms, while the phase takes 71 s —
923x slower.

The real cost is `flush()` draining 167,093 queued rows at ~2,353 rows/s. And 37%
of those rows are mechanically duplicated refinements that carry no distinguishing
information.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0100-finalize-bottleneck-is-row-writes-not-serialisation.md"
BENCH = ROOT / "collector/examples/bench_ser.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_retracts_the_previous_attribution() -> None:
    text = _text(ADR)
    assert "上一轮的定位是错的" in text
    assert "923 倍" in text


def test_adr_records_the_row_counts() -> None:
    text = _text(ADR)
    assert "167,093" in text
    assert "2,353" in text


def test_adr_records_the_duplicate_refinements() -> None:
    text = _text(ADR)
    assert "pending-refinement" in text
    assert "37%" in text


def test_adr_states_the_synthetic_benchmark_caveat() -> None:
    text = _text(ADR)
    assert "合成的" in text
    assert "不可能慢 900 倍" in text
