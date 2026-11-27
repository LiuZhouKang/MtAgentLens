# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0081: the sort reaches the component layer.

Three ADRs in a row chased the same gap: the data layer, the API and the store all
had the capability, but the user could not see it. Each layer's tests were green
because none asserted "a person can use this".

This ADR closes the chain: a pure ordering function, a toggle control, and the page
wiring them together.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0081-alert-sort-reaches-the-component.md"
SORT = ROOT / "frontend/lib/alert-sort.ts"
TOGGLE = ROOT / "frontend/components/investigation/alert-sort-toggle.tsx"
PAGE = ROOT / "frontend/components/investigation/investigations-page-client.tsx"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_ordering_is_a_pure_function() -> None:
    source = _text(SORT)
    assert "export function orderAlertsForDisplay" in source
    assert "const copy = [...alerts]" in source, "must not mutate the input"


def test_time_is_the_last_tiebreak_in_weight_order() -> None:
    """An old Unsafe must outrank a fresh Safe."""
    source = _text(SORT)
    start = source.index("copy.sort((a, b) => {")
    body = source[start : start + 700]
    assert "DECISION_RANK" in body
    assert "SEVERITY_RANK" in body
    assert "return b.timestamp_ns - a.timestamp_ns" in body


def test_the_toggle_exists_with_pressed_state() -> None:
    source = _text(TOGGLE)
    assert "aria-pressed" in source
    # The testid is a template over the option value; the values themselves must
    # be present so the ids resolve.
    assert "data-testid={`alert-sort-${option.value}`}" in source
    assert "value: 'time'" in source
    assert "value: 'weight'" in source
    # Re-clicking the active option must not fire a reload.
    assert "if (active) return;" in source


def test_the_page_orders_after_filtering() -> None:
    """Filter-then-sort; reversing them would desync facet counts and order."""
    source = _text(PAGE)
    filtered = source.index("filterAlertsByFacet(alerts, why, effectiveFacet)")
    ordered = source.index("orderAlertsForDisplay(filteredAlerts, alertSort)")
    assert filtered < ordered, "ordering must follow filtering"
    # And the ordered list is what feeds the models.
    assert "useAlertModels(orderedAlerts" in source


def test_the_toggle_is_rendered() -> None:
    source = _text(PAGE)
    assert "<AlertSortToggle" in source
    assert "AlertSortToggle" in source.split("import")[1] or "AlertSortToggle" in source


def test_adr_records_the_frontend_backend_inconsistency() -> None:
    """The frontend omits `confidence`, which the backend sorts on."""
    text = _text(ADR)
    assert "少了 confidence" in text
    assert "技术债" in text
