# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0078: the triage chain is closed — DB → API → HTTP → UI.

ADR-0077 shipped the API field but left two gaps: the frontend did not consume it,
and nothing verified the full HTTP path. Both are closed here.

The lesson worth pinning: "wrote a field nobody reads" survives unit tests, type
checks and green CI, because no test asserts that a *client* receives it.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0078-triage-chain-closed-loop.md"
API = ROOT / "frontend/lib/api.ts"
SELECTOR = ROOT / "frontend/components/system/run-selector.tsx"
WEB = ROOT / "collector/src/server/web.rs"
FRONTEND_TEST = ROOT / "frontend/__tests__/run-selector.test.tsx"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_frontend_type_carries_the_tier() -> None:
    for path in (API, SELECTOR):
        source = _text(path)
        assert "triage_tier?" in source, f"{path} must type the tier"
        assert "boundary_crossings?" in source, f"{path} must type the crossing count"


def test_the_type_marks_absence_as_meaningful() -> None:
    """Absent means "not triaged", not "low"."""
    source = _text(API)
    start = source.index("triage_tier?")
    body = source[max(0, start - 400) : start + 200]
    assert "never triaged" in body or "未分诊" in body


def test_the_label_distinguishes_tiers() -> None:
    source = _text(SELECTOR)
    assert "TRIAGE_LABELS" in source
    for label in ("low:", "moderate:", "high:", "critical:"):
        assert label in source
    # The label must actually use the tier.
    assert "triage_tier" in source
    assert "待复核·" in source


def test_an_end_to_end_http_test_exists() -> None:
    """ADR-0077 §5.2: unit-testing the parser does not prove the route works."""
    source = _text(WEB)
    assert "handle_request_serves_the_triage_tier_on_the_run_summary" in source
    start = source.index("handle_request_serves_the_triage_tier_on_the_run_summary")
    body = source[start : start + 2500]
    assert 'issue_get("/api/runs/triage-run")' in body
    assert '"triage_tier"' in body


def test_the_frontend_tests_cover_both_presence_and_absence() -> None:
    source = _text(FRONTEND_TEST)
    assert "shows the triage tier on an Uncertain run" in source
    assert "does not invent a tier for a Safe run" in source


def test_adr_states_the_remaining_ui_gaps() -> None:
    text = _text(ADR)
    assert "只在 `run-selector` 展示" in text
    assert "无排序/筛选" in text
    assert "未验证真实浏览器" in text
