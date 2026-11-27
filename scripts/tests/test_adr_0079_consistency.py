# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0079: alerts can be ordered by evidential weight, opt-in.

`get_alerts_desc` orders by `timestamp_ns DESC` only, so a `Critical`/`Unsafe`
alert interleaves by clock with an `Info`/`Safe` one. With 64/93 runs judged
`Uncertain`, the operator's queue is dominated by low-signal rows.

The fix adds `get_alerts_by_weight` and `?sort=weight` **without touching the
recency contract** — changing that default silently would break every consumer.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0079-alerts-can-be-ordered-by-weight.md"
READER = ROOT / "collector/src/responsibility/persistence/reader.rs"
WEB = ROOT / "collector/src/server/web.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_weight_reader_exists_with_a_total_order() -> None:
    source = _text(READER)
    start = source.index("pub fn get_alerts_by_weight")
    body = source[start : start + 2200]
    # Decision, then severity, then recency.
    assert "CASE decision" in body
    assert "CASE severity" in body
    # ADR-0082 removed `confidence` as a sort key: within a
    # (decision, severity) group its AUROC against the run label is ~0.31.
    assert "confidence DESC" not in body
    assert "timestamp_ns DESC" in body


def test_the_recency_contract_is_untouched() -> None:
    """A silent change here would break every existing consumer."""
    source = _text(READER)
    start = source.index("pub fn get_alerts_desc")
    body = source[start : start + 700]
    assert "ORDER BY timestamp_ns DESC" in body
    assert "CASE decision" not in body


def test_the_sort_parameter_is_opt_in() -> None:
    """ADR-0080 replaced the ad-hoc parse with a validated one; opt-in remains."""
    source = _text(WEB)
    assert "fn alert_sort_param" in source
    start = source.index("fn alert_sort_param")
    body = source[start : start + 900]
    assert '"weight" => Ok(AlertSort::Weight)' in body
    # The default (no parameter, or `time`) stays recency.
    assert '"time" => Ok(AlertSort::Time)' in body


def test_both_orderings_are_asserted_in_the_http_test() -> None:
    """The test must protect the new behaviour *and* the old contract."""
    source = _text(WEB)
    assert "handle_request_orders_alerts_by_weight_on_request" in source
    start = source.index("handle_request_orders_alerts_by_weight_on_request")
    body = source[start : start + 3500]
    assert '"the default contract stays recency-ordered"' in body
    assert '"?sort=weight must put the decisive alert first"' in body


def test_adr_states_the_frontend_and_validation_gaps() -> None:
    text = _text(ADR)
    assert "前端未接入" in text
    assert "无校验" in text or "没有报错" in text


def test_adr_flags_the_weak_confidence_signal() -> None:
    """confidence AUROC 0.53 (ADR-0065) makes it a questionable sort key."""
    text = _text(ADR)
    assert "AUROC 0.53" in text
