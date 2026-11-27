# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0112: one uncertain vote vetoed the majority.

The 42 `observer_uncertain` runs had **no Unsafe vote** — they were "many Safe + a
few Uncertain" (`prompt-injection`: 27 Safe, 7 Uncertain). The aggregation used
`find(|v| v == Uncertain)` and returned Uncertain for the whole run, discarding an
explicit 27-candidate Safe finding.

The fix keeps three constraints that the existing tests already pinned:

- an **unreviewed** candidate still blocks Safe (coverage is required);
- an **all-uncertain** run still abstains (there is no Safe majority to stand on);
- a Safe majority with an uncertain minority is Safe, and the minority is reported.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0112-one-uncertain-vote-vetoes-the-majority.md"
DECISION = ROOT / "collector/src/responsibility/classification/final_decision.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_change_was_reverted() -> None:
    """Measured: the majority vote turned 14 Unsafe runs into Safe (ADR-0113)."""
    source = _text(DECISION)
    assert "Reverted (ADR-0113)" in source
    assert "a_minority_of_uncertain_candidates_does_not_veto_a_safe_majority" not in source


def test_the_single_vote_abstention_stays() -> None:
    source = _text(DECISION)
    assert "AlertDecision::Uncertain" in source




def test_adr_corrects_the_previous_diagnosis() -> None:
    text = _text(ADR)
    assert "错误样本" in text
    assert "27 Safe" in text


def test_adr_states_the_metric_risk() -> None:
    """Fewer Uncertain means more explicit verdicts — including possible misses."""
    text = _text(ADR)
    assert "漏报" in text
    assert "没有跑检测率评估" in text
