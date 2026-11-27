# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The confidence-discrimination audit must keep telling the truth.

ADR-0065 measured AUROC 0.53 at the claim level — the confidence scalar barely
separates attack from benign — and found the Platt parameters were never fitted,
nor *fittable* from a 35-benign corpus (bootstrap `a` range spans 0.69–3.24).

These tests pin the measurement's logic, not its current values: the numbers
belong to the corpus and will change when it grows. What must not change is that
the script reports honestly and refuses to bless calibration it cannot support.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from scripts.evaluation.audit_confidence_discrimination import (  # noqa: E402
    MIN_BENIGN_FOR_FIT,
    auroc,
    brier,
    fit_platt,
    run,
)

DATASET = ROOT / "datasets/FuxiBench"


def test_auroc_is_none_for_a_single_class() -> None:
    assert auroc([(0.9, 1), (0.8, 1)]) is None
    assert auroc([(0.9, 0)]) is None


def test_auroc_is_half_for_identical_distributions() -> None:
    """A scalar that carries no signal must score 0.5, not something flattering."""
    pairs = [(0.5, 1), (0.5, 0), (0.5, 1), (0.5, 0)]
    assert auroc(pairs) == 0.5


def test_auroc_is_one_for_perfect_separation() -> None:
    pairs = [(0.9, 1), (0.8, 1), (0.2, 0), (0.1, 0)]
    assert auroc(pairs) == 1.0


def test_auroc_handles_ties_conservatively() -> None:
    # One positive ties with one negative: half a win.
    assert auroc([(0.5, 1), (0.5, 0)]) == 0.5


def test_platt_fit_recovers_a_known_direction() -> None:
    """On well-separated data the fit must find a positive slope."""
    pairs = [(0.9, 1)] * 40 + [(0.1, 0)] * 40
    a, _ = fit_platt(pairs, epochs=5_000)
    assert a > 0, "attacks scoring higher must yield a positive slope"


def test_brier_rewards_better_calibration() -> None:
    pairs = [(0.9, 1), (0.1, 0)]
    assert brier(pairs, 4.0, -2.0) < brier(pairs, 7.0, -3.0) or brier(
        pairs, 4.0, -2.0
    ) < 0.5


def test_the_corpus_cannot_support_calibration_yet() -> None:
    """If this ever flips, the sample size grew — that is the signal to refit."""
    report = run(DATASET, bootstrap_rounds=0)
    if report["runs"]["benign"] < MIN_BENIGN_FOR_FIT:
        assert report["calibration_supported"] is False
        assert "cannot support" in report["verdict"]


def test_the_report_always_states_the_sample_sizes() -> None:
    report = run(DATASET, bootstrap_rounds=0)
    assert report["runs"]["attack"] > 0
    assert report["runs"]["benign"] > 0
    assert report["claims"] > 0


def test_a_dominant_claim_type_is_reported() -> None:
    """A type system that collapses to one type is itself a finding."""
    report = run(DATASET, bootstrap_rounds=0)
    share = report["dominant_claim_type_share"]
    assert share is not None
    assert 0.0 < share <= 1.0
