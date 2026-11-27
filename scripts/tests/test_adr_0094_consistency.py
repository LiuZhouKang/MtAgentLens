# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0094: chain confidence is the weakest link, not the product.

A fresh capture showed four depth-5 tracebacks with confidence 0.0008–0.0052 —
because `compute_chain_confidence` multiplied edge confidences (0.3^5 ≈ 0.0024).
Deep chains are the most valuable root-cause output, yet the product made them
score lowest.

The aggregate is now the minimum: a chain is as trustworthy as its least-supported
step, and appending a strong edge must not weaken it. Depth stays a separate
dimension.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0094-chain-confidence-is-the-weakest-link.md"
TRACEBACK = ROOT / "collector/src/responsibility/claims/traceback.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_aggregate_is_a_minimum() -> None:
    source = _text(TRACEBACK)
    start = source.index("fn compute_chain_confidence")
    body = source[start : start + 1400]
    assert ".min(edge.confidence)" in body
    # The old multiplicative accumulation must be gone from the body.
    assert "product *=" not in body


def test_an_edge_less_chain_reports_zero() -> None:
    source = _text(TRACEBACK)
    start = source.index("fn compute_chain_confidence")
    body = source[start : start + 1400]
    assert "unwrap_or(0.0)" in body


def test_adr_records_the_measured_improvement() -> None:
    text = _text(ADR)
    assert "0.0030" in text
    assert "0.4425" in text
    assert "147" in text


def test_adr_records_the_same_name_audit_conclusion() -> None:
    text = _text(ADR)
    assert "只有一处定义" in text


def test_adr_states_the_unaudited_downstream() -> None:
    """Changing confidence changes sorting, thresholds and severity."""
    text = _text(ADR)
    assert "下游" in text
    assert "未审计" in text or "没有审计" in text


def test_adr_states_the_min_weakness() -> None:
    text = _text(ADR)
    assert "掩盖信息" in text
