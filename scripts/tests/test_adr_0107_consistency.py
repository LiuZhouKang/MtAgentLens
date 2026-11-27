# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0107: timeouts are not retryable.

A timeout means the dependency is slow, not flaky. Retrying the same request just
multiplies the wait — measured: the retried attempt (20.2 s → 40.2 s) timed out
identically, and the provenance ended as `Timeout` either way.

Stopping the retry cut finalize from 87.1 s to 57.8 s with an identical verdict.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0107-timeouts-are-not-retryable.md"
PROVIDER = ROOT / "collector/src/responsibility/observer/provider.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_timeouts_are_not_retried() -> None:
    source = _text(PROVIDER)
    assert "fn timeout_is_retryable" in source
    start = source.index("fn timeout_is_retryable")
    body = source[start : start + 200]
    assert "false" in body


def test_transient_http_errors_are_still_retryable() -> None:
    """429/5xx are cheap and likely to succeed — they keep retrying."""
    source = _text(PROVIDER)
    start = source.index("fn is_retryable")
    body = source[start : start + 500]
    assert "429" in body and "500..600" in body


def test_adr_records_the_measured_saving() -> None:
    text = _text(ADR)
    assert "57,752" in text or "57.8" in text
    assert "87,118" in text or "87.1" in text


def test_adr_explains_why_the_saving_is_34_percent_not_67() -> None:
    text = _text(ADR)
    assert "并发" in text
    assert "最慢的那个决定总时长" in text


def test_adr_records_that_degraded_predates_the_change() -> None:
    """It appeared in rc-105, before any of this round's edits."""
    text = _text(ADR)
    assert "rc-105" in text
    assert "间歇性" in text
