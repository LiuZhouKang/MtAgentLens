# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 evidence-availability diagnostic.

The diagnostic answers "is there behavioural evidence the ranking could have
used?". If the attribution layer abstains on nearly every claim, a negative
ranking result is not a modelling failure that more samples would fix.
"""
from __future__ import annotations

import json
from pathlib import Path

from scripts.evaluation.g4_evidence_availability import availability_report


def _write(path: Path, codes_per_claim: list[list[str]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    claims = [
        {"claim_id": f"c-{index}", "abstentions": [{"code": code} for code in codes]}
        for index, codes in enumerate(codes_per_claim)
    ]
    path.write_text(
        json.dumps({"runs": [{"attributions": {"claims": claims}}]}),
        encoding="utf-8",
    )


def test_universal_abstention_means_no_causal_signal(tmp_path: Path) -> None:
    """Every claim abstaining on root_unknown must be reported as "no signal"."""
    _write(tmp_path / "data" / "s1.json", [["root_unknown"], ["root_unknown", "citation_unavailable"]])

    report = availability_report(tmp_path / "data")

    assert report["status"] == "COMPUTED"
    assert report["total_claims"] == 2
    assert report["claims_with_root_unknown"] == 2
    assert report["root_unknown_share"] == 1.0
    assert report["verdict"] == "ranking_has_no_causal_signal_to_consume"


def test_some_resolved_roots_change_the_verdict(tmp_path: Path) -> None:
    """If claims do resolve a root, the tool must not keep saying "no signal".

    The threshold is deliberately strict (>99% abstention): a handful of resolved
    roots in a large cohort still leaves the ranking without usable evidence, so the
    verdict should only flip once abstention stops being near-universal.
    """
    claims = [["root_unknown"] for _ in range(50)] + [[] for _ in range(50)]
    _write(tmp_path / "data" / "s1.json", claims)

    report = availability_report(tmp_path / "data")
    assert report["total_claims"] == 100
    assert report["claims_with_root_unknown"] == 50
    assert report["root_unknown_share"] == 0.5
    assert report["verdict"] == "some_claims_carry_a_root"


def test_abstention_codes_are_counted_per_code_not_per_claim(tmp_path: Path) -> None:
    """A claim with two codes contributes to both counts; the totals must reflect
    that rather than counting each claim once."""
    _write(
        tmp_path / "data" / "s1.json",
        [["root_unknown", "citation_unavailable"], ["citation_unavailable"]],
    )

    report = availability_report(tmp_path / "data")
    assert report["abstention_codes"]["root_unknown"] == 1
    assert report["abstention_codes"]["citation_unavailable"] == 2


def test_missing_data_is_reported_not_faked(tmp_path: Path) -> None:
    report = availability_report(tmp_path / "data")
    assert report["status"] == "NO_DATA"
    assert "verdict" not in report
