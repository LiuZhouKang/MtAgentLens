# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0080: an unknown sort must be a 400, and the frontend must use the option.

ADR-0079 shipped `?sort=weight` but ignored anything else, so a caller asking for
`sort=bogus` received recency order and could not tell. Silent fallback is worse
than an error: the caller believes their request was honoured.

The frontend now passes the sort through the API client and the store, and a
failed reload surfaces an error instead of leaving a toggle that lies.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0080-invalid-sort-must-fail-and-the-ui-must-use-it.md"
WEB = ROOT / "collector/src/server/web.rs"
API = ROOT / "frontend/lib/api.ts"
STORE = ROOT / "frontend/lib/store.ts"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_parser_returns_a_result() -> None:
    source = _text(WEB)
    start = source.index("fn alert_sort_param")
    body = source[start : start + 900]
    assert "Result<AlertSort, String>" in body
    assert 'other => Err(other.to_string())' in body


def test_an_unknown_sort_is_a_400() -> None:
    source = _text(WEB)
    assert "handle_request_rejects_an_unknown_alert_sort" in source
    start = source.index("Err(value)")
    body = source[start : start + 400]
    assert "bad_request_json" in body


def test_the_client_default_sends_no_sort_parameter() -> None:
    """The historical request shape must not change for the default."""
    source = _text(API)
    start = source.index("getAlerts:")
    body = source[start : start + 700]
    assert "sort === 'weight'" in body
    assert "sort=weight" in body
    # The default branch carries no sort parameter.
    default_branch = body.split("sort=weight")[1]
    assert "sort=" not in default_branch.split("`")[1]


def test_the_store_honours_the_sort_on_every_load() -> None:
    """Switching runs must not silently reset the user's choice."""
    source = _text(STORE)
    assert "alertSort:" in source
    assert "setAlertSort" in source
    assert "api.getAlerts(runId, get().alertSort)" in source


def test_a_failed_reload_is_surfaced() -> None:
    source = _text(STORE)
    start = source.index("setAlertSort: async")
    body = source[start : start + 900]
    assert "errorMessage" in body, (
        "a failed reload must not leave a toggle that lies about the order"
    )


def test_adr_states_the_missing_component_layer() -> None:
    text = _text(ADR)
    assert "UI 组件未加切换按钮" in text
    assert "未到组件层" in text
