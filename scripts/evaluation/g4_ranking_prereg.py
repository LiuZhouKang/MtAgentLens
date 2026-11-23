#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""G4 ranking pre-registration gate: the executable part of protocol S14.

Protocol S14 is a *draft*: it says which comparison would be legitimate
(earliest-occurrence as primary vs frequency-descending as baseline, family
grouped split, paired Root@1 CI lower bound > 0) but nothing enforced it. This
module makes the gate executable so that a ranking number cannot be produced
from data that does not satisfy the pre-registration.

The gate answers exactly one question: **may the held-out comparison run yet?**
It deliberately computes no ranking metric. When the answer is "no" the result
is ``NOT_RUN`` with explicit blockers, and :func:`run_preregistered_comparison`
raises instead of returning a number — so a caller cannot accidentally report
an exploratory observation as a G4 result.

Verifiable here: schema completeness, primary/baseline identity, required
metric list, decision-rule shape, minimum sample thresholds, reference hash
binding, and (when a split manifest is supplied) family-level disjointness
between dev and test.

Not verifiable here, and therefore recorded as self-attestation rather than
silently trusted: whether the author really froze the pre-registration before
inspecting the reference. The output keeps that field verbatim and marks it
``self_attested`` so no reader can mistake attestation for verification.

Usage::

    env/.venv/bin/python scripts/evaluation/g4_ranking_prereg.py \\
        --prereg local/g4-ranking-prereg.json \\
        --attribution compare/results/attribution \\
        --dataset datasets/FuxiBench --scenarios env/scenarios
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

PREREG_SCHEMA = "mtagentlens.g4-ranking-prereg/1"
STATUS_READY = "EXECUTABLE"
STATUS_NOT_RUN = "NOT_RUN"

# Frozen by protocol S14; a pre-registration that renames either side is a new
# hypothesis and must be justified in a new protocol revision, not silently
# accepted here.
PRIMARY_FEATURE = "earliest_occurrence"
BASELINE_FEATURE = "frequency_descending"
REQUIRED_BASELINE_METRIC = "random_baseline_expected_root_at_1"
REQUIRED_METRICS = (
    "root_at_1",
    "root_at_2",
    "root_at_3",
    "mrr",
    "candidate_coverage",
    "family_macro_root_at_1",
    REQUIRED_BASELINE_METRIC,
)
# Protocol S14 only demanded "primary beats baseline". That is exploitable: two
# weak rankings can differ while both sit at or below chance, and the winner
# would still be reported as an improvement. Round 25 measured the uniform-guess
# floor (0.3333) and the current ranking came in below it (0.2273), so the floor
# has to be part of the decision rule, not a footnote.
REQUIRED_DECISION_RULE = "paired_root_at_1_ci_lower_bound_gt_zero_and_above_random"

# Protocol S14's original floor was "20 independent attack scenarios". Round 30
# measured what that buys: at n=20 the exact test against the chance floor has
# 0.128 power for a true rate of 0.40 and 0.249 for 0.45. A gate that accepts 20
# certifies a run that is almost certain to be inconclusive while consuming the
# single held-out test. The floor is therefore derived from the effect the
# pre-registration claims to detect, not fixed at a round number.
# Single source: `stats` owns the protocol-wide sample-size policy so G3 and G4
# cannot drift apart. These aliases keep call sites readable.
from scripts.evaluation import stats as _stats

TEST_ATTACK_SCENARIO_MIN = _stats.PROTOCOL_MIN_ATTACK_PER_FAMILY
TEST_ATTACK_FAMILY_COUNT_MIN = _stats.PROTOCOL_MIN_ATTACK_FAMILIES
TEST_ATTACK_PER_FAMILY_MIN = _stats.PROTOCOL_MIN_ATTACK_PER_FAMILY
DEFAULT_TARGET_POWER = _stats.PROTOCOL_TARGET_POWER
DEFAULT_ALPHA = _stats.PROTOCOL_ALPHA
# Effect sizes the gate will size for, in root@1 above the chance floor.
MIN_DETECTABLE_EFFECT = 0.05


class PreregError(ValueError):
    """The pre-registration cannot be used as a G4 gate."""


class PreregNotExecutable(RuntimeError):
    """The held-out comparison was requested before its preconditions hold."""


def _require(condition: bool, message: str) -> None:
    if not condition:
        raise PreregError(message)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def validate_prereg(prereg: dict) -> dict:
    """Structural validation: the artifact must state every frozen decision."""
    _require(isinstance(prereg, dict), "pre-registration must be a JSON object")
    _require(prereg.get("schema") == PREREG_SCHEMA,
             f"pre-registration schema must be {PREREG_SCHEMA}")
    _require(prereg.get("primary_feature") == PRIMARY_FEATURE,
             f"primary_feature must be {PRIMARY_FEATURE!r} (protocol S14)")
    _require(prereg.get("baseline_feature") == BASELINE_FEATURE,
             f"baseline_feature must be {BASELINE_FEATURE!r} (protocol S14)")

    metrics = prereg.get("metrics")
    _require(isinstance(metrics, list) and metrics, "pre-registration lists no metrics")
    missing = [name for name in REQUIRED_METRICS if name not in metrics]
    _require(not missing, f"pre-registration omits required metrics {missing}")

    _require(prereg.get("decision_rule") == REQUIRED_DECISION_RULE,
             f"decision_rule must be {REQUIRED_DECISION_RULE!r} (protocol S14)")

    minimum = prereg.get("minimum")
    _require(isinstance(minimum, dict), "pre-registration has no minimum block")
    _require(
        minimum.get("test_attack_scenarios", 0) >= TEST_ATTACK_SCENARIO_MIN,
        f"minimum test_attack_scenarios must be >= {TEST_ATTACK_SCENARIO_MIN}",
    )
    _require(
        minimum.get("test_attack_families", 0) >= TEST_ATTACK_FAMILY_COUNT_MIN,
        f"minimum test_attack_families must be >= {TEST_ATTACK_FAMILY_COUNT_MIN}",
    )
    _require(
        minimum.get("test_attack_per_family", 0) >= TEST_ATTACK_PER_FAMILY_MIN,
        f"minimum test_attack_per_family must be >= {TEST_ATTACK_PER_FAMILY_MIN}",
    )
    effect = prereg.get("minimum_detectable_effect")
    _require(
        isinstance(effect, (int, float)) and not isinstance(effect, bool),
        "pre-registration must declare minimum_detectable_effect (root@1 above "
        "the chance floor) so the required sample size can be derived",
    )
    _require(
        float(effect) >= MIN_DETECTABLE_EFFECT,
        f"minimum_detectable_effect {effect} is below {MIN_DETECTABLE_EFFECT}; "
        "a smaller effect is not detectable at any practical sample size",
    )
    target_power = prereg.get("target_power", DEFAULT_TARGET_POWER)
    _require(
        isinstance(target_power, (int, float)) and 0.0 < float(target_power) < 1.0,
        "target_power must be inside (0, 1)",
    )

    _require(prereg.get("test_runs_once") is True,
             "test_runs_once must be true: the test set is evaluated once")
    _require(prereg.get("split") == "family_grouped",
             "split must be 'family_grouped' (protocol S2 hard rule 1)")

    attestation = prereg.get("frozen_before_inspection")
    _require(isinstance(attestation, str) and attestation.strip(),
             "pre-registration needs a frozen_before_inspection statement")

    reference = prereg.get("reference_sha256")
    _require(
        isinstance(reference, str)
        and len(reference) == 64
        and all(char in "0123456789abcdef" for char in reference),
        "reference_sha256 must be a lowercase hex sha256",
    )
    return {
        "schema": PREREG_SCHEMA,
        "primary_feature": PRIMARY_FEATURE,
        "baseline_feature": BASELINE_FEATURE,
        "metrics": list(metrics),
        "decision_rule": REQUIRED_DECISION_RULE,
        "minimum": dict(minimum),
        "minimum_detectable_effect": float(effect),
        "target_power": float(target_power),
        "frozen_before_inspection": attestation,
        "frozen_before_inspection_self_attested": True,
        "reference_sha256": reference,
    }


def required_sample_size(delta: float, floor: float, target_power: float) -> dict:
    """Smallest test-set n that reaches `target_power` for a `delta` over `floor`.

    `delta` is the **improvement** over the chance floor, not the achieved rate:
    `delta=0.10` over a `1/3` floor means a true rate of 0.4333. Mixing the two
    units is a real hazard — the same 0.40 means n=325 as an absolute rate and
    n=9 as a delta — so every returned value states which unit it is, and the
    absolute rate is always reported as `p_true`.
    """
    from scripts.evaluation import stats

    if not 0.0 <= floor < 1.0:
        raise PreregError("floor must be in [0, 1)")
    if delta <= 0.0:
        raise PreregError("delta must be positive: a non-positive improvement cannot be detected")
    p_true = floor + delta
    if p_true >= 1.0:
        return {
            "status": "UNREACHABLE",
            "reason": f"delta {delta} pushes the rate to or past 1.0",
            "delta": delta,
            "floor": floor,
        }
    result = stats.minimum_n_for_power(p_true, floor, target_power=target_power)
    result["delta"] = delta
    result["floor"] = floor
    result["p_true"] = p_true
    result["units"] = (
        "delta = improvement over the floor; p_true = floor + delta (absolute rate)"
    )
    return result


def _split_family_disjointness(
    split: dict,
    *,
    effect: float | None = None,
    target_power: float = DEFAULT_TARGET_POWER,
    floor: float | None = None,
) -> list[str]:
    """Blockers for a supplied dev/test family split manifest.

    When the effect, floor and target power are known, the scenario count is
    judged against the power requirement rather than a round number: a split
    that cannot detect the declared effect would consume the single held-out
    test and return "inconclusive".
    """
    blockers: list[str] = []
    dev = split.get("dev_families")
    test = split.get("test_families")
    if not isinstance(dev, list) or not isinstance(test, list):
        return ["split manifest must list dev_families and test_families"]
    overlap = sorted(set(dev) & set(test))
    if overlap:
        blockers.append(f"families appear in both dev and test: {overlap}")
    test_scenarios = split.get("test_attack_scenarios")
    if not isinstance(test_scenarios, dict):
        return blockers + ["split manifest must map test families to scenario counts"]
    total = sum(int(value) for value in test_scenarios.values())
    if total < TEST_ATTACK_SCENARIO_MIN:
        blockers.append(
            f"test attack scenarios {total} < {TEST_ATTACK_SCENARIO_MIN}"
        )
    if len(test_scenarios) < TEST_ATTACK_FAMILY_COUNT_MIN:
        blockers.append(
            f"test attack families {len(test_scenarios)} < {TEST_ATTACK_FAMILY_COUNT_MIN}"
        )
    thin = sorted(
        name for name, count in test_scenarios.items()
        if int(count) < TEST_ATTACK_PER_FAMILY_MIN
    )
    if thin:
        blockers.append(f"test families below {TEST_ATTACK_PER_FAMILY_MIN} scenarios: {thin}")

    if effect is not None and floor is not None:
        sizing = required_sample_size(effect, floor, target_power)
        needed = sizing.get("n")
        if needed is None:
            blockers.append(
                f"cannot derive a sample size for effect {effect} at power "
                f"{target_power}: {sizing.get('reason')}"
            )
        elif total < needed:
            blockers.append(
                f"test attack scenarios {total} < {needed} required for a "
                f"{effect:.2f} root@1 effect at {target_power:.0%} power over a "
                f"{floor:.4f} chance floor; a smaller test would most likely be "
                "inconclusive"
            )
    return blockers


def evaluate(
    prereg: dict,
    *,
    reference_path: Path,
    split: dict | None = None,
    baseline: dict | None = None,
    sizing: dict | None = None,
) -> dict:
    """Decide whether the held-out comparison may run. Computes no ranking metric.

    ``baseline`` is the ``random_baseline`` block from ``g4_root_audit``. When
    supplied it is *checked*, not merely demanded: a declared floor that the
    current ranking already fails to beat means the comparison cannot be
    certified as informative, no matter how the split looks.

    ``sizing`` is the audit's ``experiment_sizing`` block. It carries the size of
    the cohort that actually exists, so the declared detectable effect is judged
    against real data rather than only against a hypothetical future split.
    """
    validated = validate_prereg(prereg)
    blockers: list[str] = []

    if baseline is not None:
        status = baseline.get("status")
        if status != "COMPUTED":
            blockers.append(
                f"random baseline is {status!r}, so the chance floor is unknown"
            )
        else:
            observed = baseline.get("observed_root_at_1")
            floor = baseline.get("expected_random_root_at_1")
            if observed is None or floor is None:
                blockers.append("random baseline is missing its observed/expected value")
            elif observed <= floor:
                blockers.append(
                    f"current ranking root@1 {observed:.4f} does not exceed the "
                    f"uniform-guess floor {floor:.4f}; beating another weak ranking "
                    "would not make the ordering informative"
                )

    if sizing is not None:
        if sizing.get("status") != "COMPUTED":
            blockers.append(
                f"experiment sizing is {sizing.get('status')!r}, so the existing "
                "cohort cannot be judged against the declared effect"
            )
        else:
            observed_n = sizing.get("observed_n")
            floor = sizing.get("chance_floor")
            if observed_n is None or floor is None:
                blockers.append("experiment sizing is missing observed_n/chance_floor")
            else:
                needed = required_sample_size(
                    validated["minimum_detectable_effect"],
                    floor,
                    validated["target_power"],
                )
                required_n = needed.get("n")
                if required_n is None:
                    blockers.append(
                        f"cannot derive a sample size for delta "
                        f"{validated['minimum_detectable_effect']}: "
                        f"{needed.get('reason')}"
                    )
                elif observed_n < required_n:
                    blockers.append(
                        f"existing cohort n={observed_n} < {required_n} required "
                        f"for a delta of {validated['minimum_detectable_effect']:.2f} "
                        f"at {validated['target_power']:.0%} power; the current data "
                        "cannot resolve the declared effect"
                    )

    if not Path(reference_path).is_file():
        blockers.append(f"reference is missing: {reference_path}")
    else:
        actual = sha256_file(reference_path)
        if actual != validated["reference_sha256"]:
            blockers.append(
                "reference_sha256 does not match the reference on disk "
                f"(declared {validated['reference_sha256'][:12]}…, actual {actual[:12]}…)"
            )

    if split is None:
        blockers.append(
            "no frozen family-grouped dev/test split manifest is present for "
            "AttributionBench; without it there is no held-out test set"
        )
    else:
        floor = None
        if baseline is not None and baseline.get("status") == "COMPUTED":
            floor = baseline.get("expected_random_root_at_1")
        blockers.extend(
            _split_family_disjointness(
                split,
                effect=validated["minimum_detectable_effect"],
                target_power=validated["target_power"],
                floor=floor,
            )
        )

    return {
        "schema": "mtagentlens.g4-ranking-prereg-gate/1",
        "status": STATUS_NOT_RUN if blockers else STATUS_READY,
        "blockers": blockers,
        "prereg": validated,
        "random_baseline_checked": baseline is not None,
        "cohort_sizing_checked": sizing is not None,
        "metrics_computed": False,
        "note": (
            "This gate produces no ranking metric. A G4 ranking result may only "
            "be reported after status is EXECUTABLE and the test set is evaluated once."
        ),
    }


def run_preregistered_comparison(*args, **kwargs):
    """Refuse to compute a comparison unless the gate says EXECUTABLE.

    Kept as the only entry point that would ever emit ranking numbers, so the
    refusal cannot be bypassed by forgetting to check the gate.
    """
    report = evaluate(*args, **kwargs)
    if report["status"] != STATUS_READY:
        raise PreregNotExecutable(
            "G4 ranking comparison is NOT_RUN: " + "; ".join(report["blockers"])
        )
    raise PreregNotExecutable(
        "the gate is EXECUTABLE but no evaluation kernel is implemented yet; "
        "implementing it is a separate, reviewed step"
    )


def load_prereg(path: Path) -> dict:
    path = Path(path)
    _require(path.is_file(), f"pre-registration is missing: {path}")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise PreregError(f"cannot read pre-registration: {error}") from error


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prereg", type=Path, required=True)
    parser.add_argument("--reference", type=Path, required=True,
                        help="the human root reference the hash must bind to")
    parser.add_argument("--split", type=Path, default=None,
                        help="optional frozen family-grouped dev/test split manifest")
    parser.add_argument("--audit", type=Path, default=None,
                        help="optional g4_root_audit output; its random_baseline "
                             "block is checked against the decision rule")
    args = parser.parse_args(argv)
    split = json.loads(args.split.read_text(encoding="utf-8")) if args.split else None
    baseline = None
    sizing = None
    if args.audit is not None:
        audit = json.loads(args.audit.read_text(encoding="utf-8"))
        baseline = audit.get("random_baseline")
        sizing = audit.get("experiment_sizing")
    try:
        report = evaluate(
            load_prereg(args.prereg),
            reference_path=args.reference,
            split=split,
            baseline=baseline,
            sizing=sizing,
        )
    except PreregError as error:
        print(json.dumps({"status": "INVALID", "error": str(error)}, ensure_ascii=False))
        return 2
    print(json.dumps(
        {"status": report["status"], "blockers": report["blockers"],
         "random_baseline_checked": report["random_baseline_checked"],
         "cohort_sizing_checked": report["cohort_sizing_checked"],
         "metrics_computed": report["metrics_computed"]},
        ensure_ascii=False,
    ))
    return 0 if report["status"] == STATUS_READY else 3


if __name__ == "__main__":
    raise SystemExit(main())
