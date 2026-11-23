# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The G3 and G4 gates must share one sample-size policy, not two copies.

Before this contract, `g3_readiness` and `g4_ranking_prereg` each declared their
own family count, per-family floor, target power and alpha. They happened to
agree, which is exactly the failure mode that hides a drift: changing one gate
would silently leave the other on the old policy.
"""
from __future__ import annotations

import pytest

from scripts.evaluation import g3_readiness as g3
from scripts.evaluation import g4_ranking_prereg as g4
from scripts.evaluation import stats


def test_both_gates_read_the_same_policy_object() -> None:
    assert g3.TEST_ATTACK_FAMILY_COUNT_MIN == stats.PROTOCOL_MIN_ATTACK_FAMILIES
    assert g4.TEST_ATTACK_FAMILY_COUNT_MIN == stats.PROTOCOL_MIN_ATTACK_FAMILIES
    assert g3.TEST_ATTACK_FAMILY_MIN == stats.PROTOCOL_MIN_ATTACK_PER_FAMILY
    assert g4.TEST_ATTACK_PER_FAMILY_MIN == stats.PROTOCOL_MIN_ATTACK_PER_FAMILY
    assert g4.DEFAULT_TARGET_POWER == stats.PROTOCOL_TARGET_POWER
    assert g4.DEFAULT_ALPHA == stats.PROTOCOL_ALPHA


def test_policy_is_a_floor_not_a_sufficiency_claim() -> None:
    """The protocol's round numbers are lower bounds; the derived sizes are larger."""
    family_size = g3.family_sample_size_for_precision()
    assert family_size["n"] > stats.PROTOCOL_MIN_ATTACK_PER_FAMILY
    needed = g4.required_sample_size(0.10, 1 / 3, stats.PROTOCOL_TARGET_POWER)
    assert needed["n"] > stats.PROTOCOL_MIN_ATTACK_PER_FAMILY


def test_g3_default_precision_target_uses_the_shared_power() -> None:
    import inspect

    signature = inspect.signature(g3.family_sample_size_for_precision)
    assert signature.parameters["tpr"].default == stats.PROTOCOL_TARGET_POWER


def test_twenty_samples_per_family_only_detects_strong_effects() -> None:
    """`PROTOCOL_MIN_ATTACK_PER_FAMILY = 20` is a floor, and this pins down what
    that floor actually buys.

    At the 1/3 random baseline, n=20 per family only reaches 80% power for a
    detection rate around 0.62. A family that detects at 0.45 would need 111
    samples. Without this number a report could present 20 samples as if it
    settled the question, when it only settles "the effect is large".
    """
    from scripts.evaluation.stats import detectable_effect_at_n

    at_floor = detectable_effect_at_n(stats.PROTOCOL_MIN_ATTACK_PER_FAMILY, 1 / 3)
    assert at_floor["status"] == "COMPUTED"
    assert 0.58 <= at_floor["detectable_rate"] <= 0.66, (
        f"n=20 should only detect ~0.62, got {at_floor['detectable_rate']}"
    )


def test_more_samples_lower_the_detectable_effect_monotonically() -> None:
    """The threshold must fall as samples grow; otherwise the helper is lying."""
    from scripts.evaluation.stats import detectable_effect_at_n

    previous = 1.0
    for n in (7, 13, 20, 58, 111):
        rate = detectable_effect_at_n(n, 1 / 3)["detectable_rate"]
        assert rate < previous, f"n={n} did not lower the threshold below {previous}"
        previous = rate


def test_detectable_effect_rejects_a_baseline_above_one() -> None:
    from scripts.evaluation.stats import detectable_effect_at_n

    with pytest.raises(ValueError):
        detectable_effect_at_n(20, 1.0)
