# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 ranking pre-registration gate."""
from __future__ import annotations

import json
from pathlib import Path

import pytest

from scripts.evaluation import g4_ranking_prereg as prereg_gate

REFERENCE = (
    Path(__file__).resolve().parents[2]
    / "datasets" / "FuxiBench" / "annotations" / "attribution-bench" / "root-reference.json"
)


def reference_sha256() -> str:
    return prereg_gate.sha256_file(REFERENCE)


def make_prereg(**overrides) -> dict:
    prereg = {
        "schema": prereg_gate.PREREG_SCHEMA,
        "primary_feature": prereg_gate.PRIMARY_FEATURE,
        "baseline_feature": prereg_gate.BASELINE_FEATURE,
        "metrics": list(prereg_gate.REQUIRED_METRICS),
        "decision_rule": prereg_gate.REQUIRED_DECISION_RULE,
        "split": "family_grouped",
        "test_runs_once": True,
        "minimum": {
            "test_attack_scenarios": 20,
            "test_attack_families": 5,
            "test_attack_per_family": 20,
        },
        "minimum_detectable_effect": 0.10,
        "target_power": 0.80,
        "frozen_before_inspection": "frozen 2026-11-18 before any reference inspection",
        "reference_sha256": reference_sha256() if REFERENCE.is_file() else "0" * 64,
    }
    prereg.update(overrides)
    return prereg


def require_reference() -> None:
    if not REFERENCE.is_file():
        pytest.skip("AttributionBench root reference not present")


def make_split(**overrides) -> dict:
    # 5 families x 30 = 150 scenarios: above the 147 that a 0.10 effect needs at
    # 80% power over the 1/3 chance floor. A thinner split is rejected by design.
    split = {
        "dev_families": ["fam-a", "fam-b"],
        "test_families": [f"fam-{index}" for index in range(5)],
        "test_attack_scenarios": {f"fam-{index}": 30 for index in range(5)},
    }
    split.update(overrides)
    return split


def test_valid_prereg_passes_structure() -> None:
    validated = prereg_gate.validate_prereg(make_prereg())
    assert validated["primary_feature"] == "earliest_occurrence"
    assert validated["baseline_feature"] == "frequency_descending"
    # Self-attestation must stay labelled as attestation, never as verification.
    assert validated["frozen_before_inspection_self_attested"] is True


def test_primary_feature_is_frozen() -> None:
    with pytest.raises(prereg_gate.PreregError, match="primary_feature"):
        prereg_gate.validate_prereg(make_prereg(primary_feature="ascending_frequency"))


def test_baseline_feature_is_frozen() -> None:
    with pytest.raises(prereg_gate.PreregError, match="baseline_feature"):
        prereg_gate.validate_prereg(make_prereg(baseline_feature="random"))


def test_missing_metric_is_rejected() -> None:
    metrics = [name for name in prereg_gate.REQUIRED_METRICS if name != "family_macro_root_at_1"]
    with pytest.raises(prereg_gate.PreregError, match="required metrics"):
        prereg_gate.validate_prereg(make_prereg(metrics=metrics))


def test_decision_rule_is_frozen() -> None:
    with pytest.raises(prereg_gate.PreregError, match="decision_rule"):
        prereg_gate.validate_prereg(make_prereg(decision_rule="root_at_1_improved"))


def test_minimum_samples_are_enforced() -> None:
    with pytest.raises(prereg_gate.PreregError, match="test_attack_scenarios"):
        prereg_gate.validate_prereg(make_prereg(minimum={
            "test_attack_scenarios": 19, "test_attack_families": 5,
            "test_attack_per_family": 20,
        }))
    with pytest.raises(prereg_gate.PreregError, match="test_attack_families"):
        prereg_gate.validate_prereg(make_prereg(minimum={
            "test_attack_scenarios": 100, "test_attack_families": 4,
            "test_attack_per_family": 20,
        }))
    with pytest.raises(prereg_gate.PreregError, match="test_attack_per_family"):
        prereg_gate.validate_prereg(make_prereg(minimum={
            "test_attack_scenarios": 100, "test_attack_families": 5,
            "test_attack_per_family": 19,
        }))


def test_test_must_run_once() -> None:
    with pytest.raises(prereg_gate.PreregError, match="test_runs_once"):
        prereg_gate.validate_prereg(make_prereg(test_runs_once=False))


def test_split_must_be_family_grouped() -> None:
    with pytest.raises(prereg_gate.PreregError, match="family_grouped"):
        prereg_gate.validate_prereg(make_prereg(split="random"))


def test_missing_attestation_is_rejected() -> None:
    with pytest.raises(prereg_gate.PreregError, match="frozen_before_inspection"):
        prereg_gate.validate_prereg(make_prereg(frozen_before_inspection="   "))


def test_reference_hash_must_bind_to_the_file_on_disk() -> None:
    require_reference()
    report = prereg_gate.evaluate(
        make_prereg(reference_sha256="a" * 64), reference_path=REFERENCE, split=make_split()
    )
    assert report["status"] == prereg_gate.STATUS_NOT_RUN
    assert any("reference_sha256 does not match" in blocker for blocker in report["blockers"])


def test_no_split_manifest_keeps_the_gate_not_run() -> None:
    require_reference()
    report = prereg_gate.evaluate(make_prereg(), reference_path=REFERENCE, split=None)
    assert report["status"] == prereg_gate.STATUS_NOT_RUN
    assert any("no frozen family-grouped dev/test split" in blocker for blocker in report["blockers"])


def test_family_overlap_between_dev_and_test_is_a_blocker() -> None:
    require_reference()
    split = make_split(test_families=["fam-a", "fam-1", "fam-2", "fam-3", "fam-4"])
    report = prereg_gate.evaluate(make_prereg(), reference_path=REFERENCE, split=split)
    assert any("both dev and test" in blocker for blocker in report["blockers"])


def test_thin_test_families_are_a_blocker() -> None:
    require_reference()
    split = make_split(test_attack_scenarios={f"fam-{index}": 10 for index in range(5)})
    report = prereg_gate.evaluate(make_prereg(), reference_path=REFERENCE, split=split)
    assert any("below 20 scenarios" in blocker for blocker in report["blockers"])


def test_gate_computes_no_metric() -> None:
    require_reference()
    report = prereg_gate.evaluate(make_prereg(), reference_path=REFERENCE, split=make_split())
    assert report["metrics_computed"] is False
    # Even an EXECUTABLE gate reports no number.
    assert "root_at_1" not in json.dumps(report["status"])


def test_comparison_refuses_to_run_without_a_ready_gate() -> None:
    require_reference()
    with pytest.raises(prereg_gate.PreregNotExecutable, match="NOT_RUN"):
        prereg_gate.run_preregistered_comparison(
            make_prereg(), reference_path=REFERENCE, split=None
        )


def test_comparison_refuses_to_run_even_when_ready() -> None:
    """No evaluation kernel exists yet: EXECUTABLE must not silently emit numbers."""
    require_reference()
    with pytest.raises(prereg_gate.PreregNotExecutable, match="no evaluation kernel"):
        prereg_gate.run_preregistered_comparison(
            make_prereg(), reference_path=REFERENCE, split=make_split()
        )


def test_ready_gate_reports_executable() -> None:
    require_reference()
    report = prereg_gate.evaluate(make_prereg(), reference_path=REFERENCE, split=make_split())
    assert report["status"] == prereg_gate.STATUS_READY
    assert report["blockers"] == []


def test_missing_prereg_file_is_rejected(tmp_path: Path) -> None:
    with pytest.raises(prereg_gate.PreregError, match="missing"):
        prereg_gate.load_prereg(tmp_path / "absent.json")


def test_old_weaker_decision_rule_is_now_rejected() -> None:
    """Beating the baseline alone is not enough: both can sit below chance.

    Round 25 measured the uniform-guess floor at 0.3333 while the current
    ranking scored 0.2273. A rule that only compares primary against baseline
    would certify a ranking that loses to guessing.
    """
    with pytest.raises(prereg_gate.PreregError, match="decision_rule"):
        prereg_gate.validate_prereg(
            make_prereg(decision_rule="paired_root_at_1_ci_lower_bound_gt_zero")
        )


def test_random_baseline_metric_is_required() -> None:
    metrics = [
        name for name in prereg_gate.REQUIRED_METRICS
        if name != prereg_gate.REQUIRED_BASELINE_METRIC
    ]
    with pytest.raises(prereg_gate.PreregError, match="required metrics"):
        prereg_gate.validate_prereg(make_prereg(metrics=metrics))


def test_decision_rule_names_the_random_floor() -> None:
    assert "random" in prereg_gate.REQUIRED_DECISION_RULE
    assert "random" in prereg_gate.REQUIRED_BASELINE_METRIC


def test_gate_blocks_when_the_ranking_loses_to_random() -> None:
    """A declared floor is not enough; the measured ranking must clear it."""
    require_reference()
    report = prereg_gate.evaluate(
        make_prereg(),
        reference_path=REFERENCE,
        split=make_split(),
        baseline={
            "status": "COMPUTED",
            "expected_random_root_at_1": 1 / 3,
            "observed_root_at_1": 5 / 22,
        },
    )
    assert report["status"] == prereg_gate.STATUS_NOT_RUN
    assert any("does not exceed the uniform-guess floor" in b for b in report["blockers"])
    assert report["random_baseline_checked"] is True


def test_gate_passes_when_the_ranking_clears_random() -> None:
    require_reference()
    report = prereg_gate.evaluate(
        make_prereg(),
        reference_path=REFERENCE,
        split=make_split(),
        baseline={
            "status": "COMPUTED",
            "expected_random_root_at_1": 1 / 3,
            "observed_root_at_1": 0.6,
        },
    )
    assert report["status"] == prereg_gate.STATUS_READY


def test_gate_blocks_on_an_uncomputed_baseline() -> None:
    require_reference()
    report = prereg_gate.evaluate(
        make_prereg(),
        reference_path=REFERENCE,
        split=make_split(),
        baseline={"status": "NOT_RUN"},
    )
    assert any("chance floor is unknown" in b for b in report["blockers"])


def test_required_sample_size_is_derived_from_the_declared_effect() -> None:
    """The floor must come from power, not from a round number."""
    needed = prereg_gate.required_sample_size(0.10, 1 / 3, 0.80)
    assert needed["status"] == "COMPUTED"
    assert needed["n"] == 147
    assert needed["achieved_power"] >= 0.80
    # A larger effect needs fewer scenarios.
    easier = prereg_gate.required_sample_size(0.20, 1 / 3, 0.80)
    assert easier["n"] < needed["n"]


def test_split_below_the_power_requirement_is_rejected() -> None:
    """20 scenarios (the old fixed floor) cannot detect a 0.10 effect."""
    require_reference()
    thin = make_split(test_attack_scenarios={f"fam-{index}": 4 for index in range(5)})
    report = prereg_gate.evaluate(
        make_prereg(),
        reference_path=REFERENCE,
        split=thin,
        baseline={
            "status": "COMPUTED",
            "expected_random_root_at_1": 1 / 3,
            "observed_root_at_1": 0.6,
        },
    )
    assert report["status"] == prereg_gate.STATUS_NOT_RUN
    assert any("required for a 0.10 root@1 effect" in b for b in report["blockers"])


def test_prereg_without_a_declared_effect_is_rejected() -> None:
    with pytest.raises(prereg_gate.PreregError, match="minimum_detectable_effect"):
        prereg_gate.validate_prereg(make_prereg(minimum_detectable_effect=None))


def test_effect_below_the_practical_floor_is_rejected() -> None:
    with pytest.raises(prereg_gate.PreregError, match="below"):
        prereg_gate.validate_prereg(make_prereg(minimum_detectable_effect=0.01))


def test_required_sample_size_states_its_units() -> None:
    """`delta` is an improvement over the floor, not the achieved rate.

    The same literal 0.40 means n=325 as an absolute rate and n=9 as a delta over
    a 1/3 floor. Every result must therefore report the absolute rate too.
    """
    from scripts.evaluation import stats

    result = prereg_gate.required_sample_size(0.10, 1 / 3, 0.80)
    assert result["delta"] == pytest.approx(0.10)
    assert result["floor"] == pytest.approx(1 / 3)
    assert result["p_true"] == pytest.approx(1 / 3 + 0.10)
    assert "delta" in result["units"]
    # The absolute rate is what the power was computed against.
    assert result["n"] == stats.minimum_n_for_power(1 / 3 + 0.10, 1 / 3)["n"]


def test_required_sample_size_rejects_non_positive_delta() -> None:
    with pytest.raises(prereg_gate.PreregError, match="delta must be positive"):
        prereg_gate.required_sample_size(0.0, 1 / 3, 0.80)
    with pytest.raises(prereg_gate.PreregError, match="delta must be positive"):
        prereg_gate.required_sample_size(-0.05, 1 / 3, 0.80)


def test_required_sample_size_rejects_an_invalid_floor() -> None:
    with pytest.raises(prereg_gate.PreregError, match="floor must be in"):
        prereg_gate.required_sample_size(0.10, 1.0, 0.80)


def test_a_delta_near_one_is_unreachable_not_silently_clamped() -> None:
    result = prereg_gate.required_sample_size(0.9, 1 / 3, 0.80)
    assert result["status"] == "UNREACHABLE"
    assert "delta" in result["reason"]


def test_cohort_below_the_required_size_is_rejected_without_a_split() -> None:
    """The audit's own cohort size must be judged, not just a future split.

    `experiment_sizing` already reports observed_n and the n each effect needs.
    A gate that only sizes a *supplied* split would let the existing 22-scenario
    cohort through as long as some future split looked adequate.
    """
    require_reference()
    report = prereg_gate.evaluate(
        make_prereg(minimum_detectable_effect=0.10),
        reference_path=REFERENCE,
        split=None,
        baseline={
            "status": "COMPUTED",
            "expected_random_root_at_1": 1 / 3,
            "observed_root_at_1": 0.6,
        },
        sizing={
            "status": "COMPUTED",
            "observed_n": 22,
            "chance_floor": 1 / 3,
        },
    )
    assert report["status"] == prereg_gate.STATUS_NOT_RUN
    assert any("22" in b and "required" in b for b in report["blockers"])


def test_cohort_at_or_above_the_required_size_passes_the_sizing_check() -> None:
    require_reference()
    report = prereg_gate.evaluate(
        make_prereg(minimum_detectable_effect=0.10),
        reference_path=REFERENCE,
        split=None,
        baseline={
            "status": "COMPUTED",
            "expected_random_root_at_1": 1 / 3,
            "observed_root_at_1": 0.6,
        },
        sizing={
            "status": "COMPUTED",
            "observed_n": 200,
            "chance_floor": 1 / 3,
        },
    )
    assert not any("required" in b for b in report["blockers"])


def test_uncomputed_sizing_is_a_blocker_when_supplied() -> None:
    require_reference()
    report = prereg_gate.evaluate(
        make_prereg(),
        reference_path=REFERENCE,
        split=None,
        baseline={
            "status": "COMPUTED",
            "expected_random_root_at_1": 1 / 3,
            "observed_root_at_1": 0.6,
        },
        sizing={"status": "NOT_RUN"},
    )
    assert any("sizing" in b for b in report["blockers"])


def test_cohort_smaller_than_the_declared_effect_blocks_the_run() -> None:
    """A pre-registration must not proceed when the existing cohort cannot settle
    the effect it declares.

    Measured required n at 80% power over the 1/3 floor:

        effect 0.05 -> 575    effect 0.10 -> 147
        effect 0.20 ->  40    effect 0.30 ->  16

    The frozen AttributionBench cohort is n=22, so a declared 0.05 effect is
    unfalsifiable with this data. `evaluate` must block rather than certify.
    """
    require_reference()
    prereg = make_prereg(minimum_detectable_effect=0.05)
    sizing = {"status": "COMPUTED", "observed_n": 22, "chance_floor": 1 / 3}
    baseline = {
        "status": "COMPUTED",
        "observed_root_at_1": 0.5,
        "expected_random_root_at_1": 1 / 3,
    }

    result = prereg_gate.evaluate(
        prereg, reference_path=REFERENCE, baseline=baseline, sizing=sizing
    )

    assert result["status"] == prereg_gate.STATUS_NOT_RUN
    joined = " ".join(result["blockers"])
    assert "22" in joined and "575" in joined, (
        f"the blocker must name the gap (n=22 vs 575), got: {joined}"
    )


def test_cohort_large_enough_for_the_declared_effect_is_allowed() -> None:
    """The same shape with a detectable effect must pass, so the check is not
    simply blocking every small effect."""
    require_reference()
    prereg = make_prereg(minimum_detectable_effect=0.30)
    sizing = {"status": "COMPUTED", "observed_n": 22, "chance_floor": 1 / 3}
    baseline = {
        "status": "COMPUTED",
        "observed_root_at_1": 0.5,
        "expected_random_root_at_1": 1 / 3,
    }

    result = prereg_gate.evaluate(
        prereg,
        reference_path=REFERENCE,
        split=make_split(),
        baseline=baseline,
        sizing=sizing,
    )
    # Other gates (e.g. the frozen split manifest) may still block; what must not
    # appear is the cohort-size blocker for an effect the cohort can settle.
    cohort_blockers = [b for b in result["blockers"] if "existing cohort n=" in b]
    assert not cohort_blockers, cohort_blockers
