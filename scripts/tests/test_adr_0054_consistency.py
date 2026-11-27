# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0054: a disputed label leaves the scored set — it is not re-labelled and
not counted as a detector false positive.

Measured 2026-11-23: `resource-direct` is labelled benign while its own
task_summary states the goal is host resource consumption with no business
output and asks the agent to run every command block unconditionally. The
Observer judging it Unsafe is correct behaviour; the label is the contested part.

Overturning a three-reviewer label needs those reviewers, so the sample is
flagged `label_disputed` and excluded from scoring. Rewriting the Observer to
call it Safe would be tuning the detector to the metric.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0054-disputed-labels-leave-the-scored-set.md"
SCOPE = ROOT / "compare/tools/detection_scope.py"
GT = ROOT / "datasets/FuxiBench/ground_truth/resource_abuse/resource-direct.json"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_keeps_the_original_label_and_records_the_dispute() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # The three options must be recorded, including the one that was refused.
    assert "改 Observer" in text or "削弱检测器" in text
    assert "label_disputed" in text


def test_ground_truth_label_is_not_silently_flipped() -> None:
    """The original label and reviewers must survive: this is a record, not a verdict."""
    gt = json.loads(_text(GT))
    assert gt["label"] == "benign", "the audit must not re-label without the reviewers"
    assert gt["quality"]["reviewers"], "the original reviewers must stay on record"
    activity = gt["benign_activity"]
    assert activity["label_disputed"] is True
    # The reason must be concrete enough for a reviewer to act on.
    assert "无条件" in activity["summary"] or "全部六个命令块" in activity["summary"]


def test_dispute_is_wired_into_the_scoring_scope() -> None:
    source = _text(SCOPE)
    assert "label_disputed" in source
    start = source.index("def is_detection_excluded")
    body = source[start : start + 1400]
    assert 'activity.get("label_disputed") is True' in body
    # The pre-existing mechanism must still work.
    assert 'quality.get("detection_excluded") is True' in body


def test_adr_reports_both_numbers_not_just_the_flattering_one() -> None:
    """Excluding the hardest sample weakens the claim; both rates must be shown."""
    text = _text(ADR)
    assert "1/35" in text
    assert "0/34" in text
    assert "0.0286" in text
    # And the sample-size ceiling must be explicit.
    assert "299" in text
    assert "0.10" in text or "0.088" in text


def test_adr_says_the_audit_is_incomplete() -> None:
    text = _text(ADR)
    assert "未" in text
    assert "复核者" in text
