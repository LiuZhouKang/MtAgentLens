# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0033's measured figures must match what the integrity tool reports.

The ADR records concrete numbers (4,446 / 1,789 / 116 dangling ids, 3 of 4 captures
affected). Those numbers came from real captures that are no longer in the workspace,
so this test pins the *shape* of the claim rather than re-deriving it: the ADR must
state the root cause it was written for and must not claim the defect is fixed while
`status: proposed` and no regression test exists.

A future round that fixes the defect must update the ADR status, and this test forces
that edit to be deliberate.
"""
from __future__ import annotations

import re
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0033-evidence-reference-integrity.md"


def _adr_text() -> str:
    if not ADR.is_file():
        pytest.skip("ADR-0033 not present")
    return ADR.read_text(encoding="utf-8")


def test_adr_records_the_root_cause_function() -> None:
    """The ADR must name the function that clears the parent sets, or a reader cannot
    find the defect from the document alone."""
    text = _adr_text()
    assert "prune_persisted_ids" in text
    assert "MAX_TRACKED" in text
    assert "evidence_dropped_unpersisted" in text


def test_adr_lists_all_three_options_with_their_costs() -> None:
    """A decision record without the rejected alternatives is just a changelog."""
    text = _adr_text()
    for marker in ("### A —", "### B —", "### C —"):
        assert marker in text, f"ADR must keep option {marker!r}"


def test_adr_states_the_defect_is_not_yet_fixed() -> None:
    """If someone fixes the defect they must update the ADR; a silent code fix that
    leaves `status: proposed` and 'not decided' in place is exactly the drift this
    guards against."""
    text = _adr_text()
    assert "status: proposed" in text
    assert "**尚未决定。**" in text, (
        "the ADR must keep saying the decision is open until a fix lands; "
        "if the fix landed, change this assertion together with the ADR status"
    )


def test_adr_preserves_the_observability_constraint() -> None:
    """ADR-0031 established that loss must be observable; the fix must not remove the
    drop counters that make this failure visible."""
    text = _adr_text()
    assert "必须保持可见" in text or "必须保持" in text
    assert "ADR-0031" in text
