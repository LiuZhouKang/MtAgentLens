# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G3 calibration/dev/test readiness gate."""
from __future__ import annotations

from pathlib import Path

import pytest

from scripts.evaluation import g3_readiness as g3
from scripts.evaluation import stats


def make_groups(
    *, calibration_benign: int = 299, dev_benign: int = 80,
    dev_attack_per_family: int = 16, test_benign: int = 299,
    test_attack_per_family: int = 60,
) -> list[dict]:
    groups: list[dict] = []
    for index in range(calibration_benign):
        groups.append({"group_id": f"cal-{index}", "attack_family": None,
                       "label": "benign", "split": "calibration"})
    for index in range(dev_benign):
        groups.append({"group_id": f"dev-b-{index}", "attack_family": None,
                       "label": "benign", "split": "dev"})
    for family in range(5):
        for index in range(dev_attack_per_family):
            groups.append({"group_id": f"dev-a-{family}-{index}",
                           "attack_family": f"attack-{family}",
                           "label": "attack", "split": "dev"})
    for index in range(test_benign):
        groups.append({"group_id": f"test-b-{index}", "attack_family": None,
                       "label": "benign", "split": "test"})
    for family in range(5):
        for index in range(test_attack_per_family):
            groups.append({"group_id": f"test-a-{family}-{index}",
                           "attack_family": f"attack-{family}",
                           "label": "attack", "split": "test"})
    return groups


def test_ready_split_has_no_blockers(tmp_path: Path) -> None:
    assert g3._blockers(make_groups()) == []


def test_small_cohort_lists_every_missing_sample_rule() -> None:
    groups = make_groups(calibration_benign=10, dev_benign=10,
                         dev_attack_per_family=1, test_benign=10,
                         test_attack_per_family=1)
    blockers = g3._blockers(groups)
    text = "\n".join(blockers)
    assert "calibration benign groups 10 < 299" in text
    assert "test benign groups 10 < 299" in text
    assert f"test attack groups 5 < {g3.minimum_attack_total()}" in text
    assert f"dev attack groups 5 < {g3.policy_dev_attack_min()}" in text


def test_calibration_attack_is_a_blocker() -> None:
    groups = make_groups()
    groups[0]["label"] = "attack"
    groups[0]["attack_family"] = "attack-0"
    assert "calibration contains attack groups" in g3._blockers(groups)


def test_attack_family_missing_from_dev_and_test_is_visible() -> None:
    groups = [
        group for group in make_groups()
        if not group["group_id"].startswith("dev-a-4-")
    ]
    assert any("attack family 'attack-4' missing from dev" in b for b in g3._blockers(groups))
    groups = [
        group for group in make_groups()
        if not group["group_id"].startswith("test-a-4-")
    ]
    assert any("attack family 'attack-4' missing from test" in b for b in g3._blockers(groups))


def test_current_fuxibench_readiness_is_not_run() -> None:
    root = Path(__file__).resolve().parents[2]
    dataset = root / "datasets" / "FuxiBench"
    scenarios = root / "env" / "scenarios"
    if not (dataset / "ground_truth").is_dir() or not scenarios.is_dir():
        pytest.skip("FuxiBench release or scenario corpus not present")
    report = g3.readiness_from_dataset(dataset, scenarios)
    assert report["status"] == "NOT_RUN"
    assert report["counts"]["calibration_benign"] == 0
    # 14, not 15: resource-direct is label_disputed (ADR-0054) and leaves the split.
    assert report["counts"]["test_benign"] == 14
    assert report["counts"]["test_attack"] == 35
    assert any("no benign-only calibration split" in blocker for blocker in report["blockers"])


def test_zero_event_interval_matches_protocol_formula() -> None:
    lower, upper = stats.clopper_pearson_interval(0, 299, one_sided=True)
    assert lower == 0.0
    assert upper == pytest.approx(1 - 0.05 ** (1 / 299))


def test_family_sample_size_is_derived_from_interval_width() -> None:
    """20 per family gives a 0.335-wide TPR interval; the floor must come from precision."""
    from scripts.evaluation import stats

    # The problem the derived floor solves.
    low, high = stats.wilson_interval(16, 20)  # TPR 0.80 at n=20
    assert high - low == pytest.approx(0.335, abs=1e-3)

    sized = g3.family_sample_size_for_precision(0.80)
    assert sized["status"] == "COMPUTED"
    assert sized["n"] == 60
    assert sized["achieved_width"] <= g3.FAMILY_TPR_INTERVAL_WIDTH_MAX


def test_split_with_only_the_absolute_floor_per_family_is_rejected() -> None:
    """Clearing the protocol's round number is not enough to report a family TPR."""
    groups = make_groups(test_attack_per_family=20)
    blockers = g3._blockers(groups)
    assert any("required for a family TPR Wilson interval" in b for b in blockers)


def test_policy_reports_the_derived_family_sample_size() -> None:
    root = Path(__file__).resolve().parents[2]
    dataset = root / "datasets" / "FuxiBench"
    scenarios = root / "env" / "scenarios"
    if not (dataset / "ground_truth").is_dir() or not scenarios.is_dir():
        pytest.skip("FuxiBench release or scenario corpus not present")
    report = g3.readiness_from_dataset(dataset, scenarios)
    assert report["policy"]["family_tpr_sample_size"] == 60
    assert report["policy"]["family_tpr_interval_width_max"] == 0.20


def test_total_attack_floor_cannot_contradict_the_family_floor() -> None:
    """The total floor must be reachable given the per-family requirement.

    The old fixed `TEST_ATTACK_MIN = 100` was unreachable as a binding
    constraint: the family check already demands 60 per family across 5 families
    (300 total), so any dataset that could pass the family check automatically
    clears 100. Reporting "100 total" as the requirement invites a campaign three
    times too small, so the total is now derived from the family floor.
    """
    family_floor = g3.family_sample_size_for_precision()["n"]
    implied_total = family_floor * g3.TEST_ATTACK_FAMILY_COUNT_MIN
    assert g3.minimum_attack_total() == implied_total
    assert g3.minimum_attack_total() > 100


def test_a_hundred_attacks_cannot_pass_the_gate() -> None:
    """A campaign sized to the old total floor must be visibly insufficient."""
    groups = make_groups(test_attack_per_family=20)  # 5 families x 20 test attacks
    test_attacks = sum(
        1 for group in groups
        if group["label"] == "attack" and group["split"] == "test"
    )
    assert test_attacks == 100
    blockers = g3._blockers(groups)
    assert blockers, "100 attacks must not pass"


def test_dev_floor_scales_with_family_count_not_precision() -> None:
    """Dev is for debugging, so its floor must not demand the test-size cohort.

    A precision-derived dev floor would require the same 300 scenarios as test,
    which defeats the point of a cheap dev split.
    """
    assert g3.policy_dev_attack_min() == (
        g3.DEV_ATTACK_PER_FAMILY_MIN * g3.TEST_ATTACK_FAMILY_COUNT_MIN
    )
    assert g3.policy_dev_attack_min() < g3.minimum_attack_total(), (
        "dev must be cheaper than the test cohort, otherwise it cannot serve as "
        "an iteration split"
    )


def test_dev_floor_is_reported_as_per_family_not_a_bare_total() -> None:
    """A flat total cannot say which family is missing during development."""
    groups = make_groups(dev_attack_per_family=1)
    blockers = g3._blockers(groups)
    text = "\n".join(blockers)
    assert "per family" in text and "families)" in text
