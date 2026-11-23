# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0034 records a decision that changes claim semantics; pin its load-bearing facts.

The two options cost very different things (10x evidence writes vs `Unproven` growing
3.5x), and both numbers came from single captures that are no longer in the workspace.
This test keeps the ADR from drifting into a summary that omits either cost, and keeps
it honest about being undecided.
"""
from __future__ import annotations

from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0034-phase1-evidence-persistence.md"


def _text() -> str:
    if not ADR.is_file():
        pytest.skip("ADR-0034 not present")
    return ADR.read_text(encoding="utf-8")


def test_adr_names_the_root_cause_site() -> None:
    """A reader must be able to find the defect from the document alone."""
    text = _text()
    assert "trigger()" in text
    assert "PersistRecord::Evidence" in text
    assert "MAX_REVIEW_EVIDENCE" in text


def test_adr_keeps_both_options_and_their_measured_costs() -> None:
    """Option A's write amplification and option B's claim-state shift are the whole
    decision; dropping either turns this into a changelog."""
    text = _text()
    assert "### A —" in text
    assert "### B —" in text
    assert "10 倍" in text, "option A's ~10x write volume must stay quoted"
    assert "3.5×" in text, "option B's Unproven growth must stay quoted"


def test_adr_records_that_phase2_is_already_fixed() -> None:
    """A future fix must not re-open phase2: §134 reached 0% dangling and that must be
    preserved, not renegotiated."""
    text = _text()
    assert "0% 悬空" in text or "0.0%" in text
    assert "phase2" in text


def test_adr_is_still_undecided() -> None:
    """The decision changes claim semantics, so a code change that leaves this text in
    place would be unreviewed. Updating the status must be deliberate."""
    text = _text()
    assert "status: proposed" in text
    assert "**尚未决定。**" in text


def test_adr_records_that_option_b_only_hides_the_defect() -> None:
    """§154 measured that dropping citations makes `references_resolve` pass vacuously.

    Without this recorded, a future reader could still pick option B believing it
    fixes the gate rather than silencing it.
    """
    text = _text()
    assert "空洞通过" in text or "vacuous" in text
    assert "unverified" in text, (
        "the ADR must state that zero citations is unverified, not usable"
    )
