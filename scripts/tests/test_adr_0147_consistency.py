# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0147: the filter's verdict impact is unverifiable in this environment.

ADR-0146 filtered introspection actions at `push_action`, raising the link rate from
76.0% to 94.2%. That change lives on the *capture* path, so replaying a frozen
checkpoint cannot exercise it — only a fresh capture can.

Re-capturing an attack scenario needs `compare/scripts/run/pilot_observer.py`, which
refuses to run without `MTL_ALLOW_PAID=1`. That is a paid operation requiring explicit
user authorisation, so the impact stays unverified.

What *is* verified: the benign side shows no regression (3 captures, Uncertain / 6
claims each), and the three independent gains (link rate, linked count, storage).
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0147-the-filter-verdict-impact-is-unverifiable-here.md"
HARNESS = ROOT / "scripts/evaluation/final_campaign_harness.py"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_change_is_on_the_capture_path() -> None:
    """That is why replay cannot exercise it."""
    source = _text(BUFFER)
    start = source.index("pub fn push_action")
    assert "is_introspection_action" in source[start : start + 400]


def test_paid_execution_is_gated() -> None:
    source = _text(HARNESS)
    assert "MTL_ALLOW_PAID" in source
    assert "paid execution requires" in source


def test_adr_separates_verified_from_unverified() -> None:
    text = _text(ADR)
    assert "已验证" in text
    assert "未验证" in text
    assert "94.2%" in text


def test_adr_does_not_claim_a_verdict_improvement() -> None:
    text = _text(ADR)
    assert "判决改善" in text
    assert "未知" in text
