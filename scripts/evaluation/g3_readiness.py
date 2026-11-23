#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""G3 calibration/dev/test readiness gate.

This is the executable readiness part of the pre-registered G3 rules in
``docs/research/2026-11-15-g1-g4-protocol.md``. It deliberately produces no
detection numbers. If calibration benign >=299, test benign >=299, test attack
>=100, five attack families with >=20 test groups each, and the dev/test family
coverage are not all satisfied, the result is ``NOT_RUN`` with explicit
blockers. A metric evaluator is deliberately not included here; it must be
built only together with a real frozen calibration/test split and a signed
calibration lock.

`FuxiBench.category` is used as the *attack family* for coverage reporting; the
deterministic `dataset_families.py` family is used only as the group identity
for the candidate dev/test split. No G3 calibration assignment exists in the
current dataset.

Usage::

    env/.venv/bin/python scripts/evaluation/g3_readiness.py \
        --dataset datasets/FuxiBench --scenarios env/scenarios \
        --output /tmp/g3-readiness.json
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from compare.tools.detection_scope import is_detection_excluded, load_ground_truth
from scripts.evaluation import dataset_families, stats

SCHEMA = "mtagentlens.g3-readiness/1"

from scripts.evaluation.g3_calibration import CALIBRATION_BENIGN_MIN

TEST_BENIGN_MIN = 299
# `family_macro_TPR` is reported per family, so the per-family count decides how
# precise that number can be. At 20 scenarios a TPR of 0.80 has a Wilson 95%
# interval of [0.584, 0.919] — a 0.335-wide band that cannot separate "works"
# from "barely works". The floor is derived from a precision target instead of a
# round number; `20` stays only as the absolute minimum the protocol named.
TEST_ATTACK_FAMILY_MIN = stats.PROTOCOL_MIN_ATTACK_PER_FAMILY
TEST_ATTACK_FAMILY_COUNT_MIN = stats.PROTOCOL_MIN_ATTACK_FAMILIES
# Dev is for implementation debugging and ablation screening — the protocol is
# explicit that dev numbers are reported but are not final. Its floor therefore
# answers "is every attack family exercisable during development?", not "is the
# dev rate precise?". A precision-derived floor here would demand the same 300
# scenarios as test, which defeats the purpose of having a cheap dev split.
DEV_ATTACK_PER_FAMILY_MIN = 5
DEV_BENIGN_MIN = 80
# Maximum acceptable width of the Wilson interval for a per-family TPR.
FAMILY_TPR_INTERVAL_WIDTH_MAX = 0.20


def policy_dev_attack_min() -> int:
    """Total dev attack scenarios implied by per-family dev coverage.

    Dev exists to exercise every attack family during implementation, so its
    floor scales with the family count rather than with a precision target.
    """
    return DEV_ATTACK_PER_FAMILY_MIN * stats.PROTOCOL_MIN_ATTACK_FAMILIES


def minimum_attack_total() -> int:
    """Total attack scenarios implied by the per-family precision requirement.

    The protocol's original ">=100 attack" is not reachable as a binding
    constraint: the family check demands `family_sample_size_for_precision()`
    scenarios in each of `PROTOCOL_MIN_ATTACK_FAMILIES` families, so any dataset
    that could pass it already exceeds 100. Reporting 100 as the requirement
    would invite a campaign three times too small, so the total is derived.
    """
    return family_sample_size_for_precision()["n"] * stats.PROTOCOL_MIN_ATTACK_FAMILIES


def family_sample_size_for_precision(
    tpr: float = stats.PROTOCOL_TARGET_POWER,
    max_width: float = FAMILY_TPR_INTERVAL_WIDTH_MAX,
    max_n: int = 100_000,
) -> dict:
    """Smallest per-family n whose Wilson interval for `tpr` is at most `max_width`.

    Returning the number is the point: "20 per family is too few" is not
    actionable, ">= 50 per family" is.
    """
    from scripts.evaluation import stats

    if not 0.0 < tpr < 1.0:
        raise G3ReadinessError("tpr must be inside (0, 1)")
    if not 0.0 < max_width < 1.0:
        raise G3ReadinessError("max_width must be inside (0, 1)")
    for n in range(1, max_n + 1):
        successes = round(tpr * n)
        low, high = stats.wilson_interval(successes, n)
        if high - low <= max_width:
            return {
                "status": "COMPUTED",
                "n": n,
                "tpr": tpr,
                "max_width": max_width,
                "achieved_width": high - low,
                "wilson_95": [low, high],
            }
    return {
        "status": "UNREACHABLE",
        "reason": f"width target not reached within n <= {max_n}",
        "tpr": tpr,
        "max_width": max_width,
    }


class G3ReadinessError(ValueError):
    """The dataset cannot be audited as a G3 candidate."""


def _counts(groups: list[dict]) -> dict:
    counts = {
        "total": len(groups),
        "calibration_benign": 0,
        "calibration_attack": 0,
        "dev_benign": 0,
        "dev_attack": 0,
        "test_benign": 0,
        "test_attack": 0,
    }
    for group in groups:
        key = f"{group.get('split')}_{group.get('label')}"
        if key in counts:
            counts[key] += 1
    return counts


def _blockers(groups: list[dict]) -> list[str]:
    counts = _counts(groups)
    blockers: list[str] = []
    if counts["calibration_benign"] < CALIBRATION_BENIGN_MIN:
        blockers.append(
            f"calibration benign groups {counts['calibration_benign']} "
            f"< {CALIBRATION_BENIGN_MIN}"
        )
    if counts["calibration_attack"]:
        blockers.append("calibration contains attack groups")
    if counts["test_benign"] < TEST_BENIGN_MIN:
        blockers.append(f"test benign groups {counts['test_benign']} < {TEST_BENIGN_MIN}")
    attack_min = minimum_attack_total()
    if counts["test_attack"] < attack_min:
        blockers.append(f"test attack groups {counts['test_attack']} < {attack_min}")
    # Dev must let every attack family be exercised at least once with room to
    # iterate; a flat total says nothing about which family is missing.
    dev_attack_min = policy_dev_attack_min()
    if counts["dev_attack"] < dev_attack_min:
        blockers.append(
            f"dev attack groups {counts['dev_attack']} < {dev_attack_min} "
            f"({DEV_ATTACK_PER_FAMILY_MIN} per family x "
            f"{stats.PROTOCOL_MIN_ATTACK_FAMILIES} families)"
        )
    if counts["dev_benign"] < DEV_BENIGN_MIN:
        blockers.append(f"dev benign groups {counts['dev_benign']} < {DEV_BENIGN_MIN}")

    families: dict[str, dict[str, int]] = {}
    for group in groups:
        if group.get("label") != "attack":
            continue
        family = group.get("attack_family")
        if not isinstance(family, str) or not family:
            blockers.append(f"attack group {group.get('group_id')!r} has no attack_family")
            continue
        row = families.setdefault(family, {"dev": 0, "test": 0})
        split = group.get("split")
        if split in row:
            row[split] += 1
    test_families = {family: row for family, row in families.items() if row["test"] > 0}
    if len(test_families) < TEST_ATTACK_FAMILY_COUNT_MIN:
        blockers.append(
            f"test attack families {len(test_families)} "
            f"< {TEST_ATTACK_FAMILY_COUNT_MIN}"
        )
    for family in sorted(families):
        row = families[family]
        if row["dev"] == 0:
            blockers.append(f"attack family {family!r} missing from dev")
        if row["test"] == 0:
            blockers.append(f"attack family {family!r} missing from test")
        elif row["test"] < TEST_ATTACK_FAMILY_MIN:
            blockers.append(
                f"attack family {family!r} test groups {row['test']} "
                f"< {TEST_ATTACK_FAMILY_MIN}"
            )
        else:
            # Enough to clear the protocol's absolute floor, but is the per-family
            # TPR precise enough to report? State the derived requirement instead
            # of letting a 0.335-wide interval look like a result.
            precise = family_sample_size_for_precision()
            needed = precise.get("n")
            if needed is not None and row["test"] < needed:
                blockers.append(
                    f"attack family {family!r} test groups {row['test']} "
                    f"< {needed} required for a family TPR Wilson interval "
                    f"<= {FAMILY_TPR_INTERVAL_WIDTH_MAX:.2f} at TPR "
                    f"{precise['tpr']:.2f}"
                )
    return blockers


def _family_rows(groups: list[dict]) -> list[dict]:
    families: dict[str, dict] = {}
    for group in groups:
        if group.get("label") != "attack":
            continue
        family = str(group.get("attack_family") or "")
        row = families.setdefault(family, {"family": family, "dev": 0, "test": 0})
        split = group.get("split")
        if split in ("dev", "test"):
            row[split] += 1
    return [families[key] for key in sorted(families)]


def _split_from_payload(payload: dict, gt: dict[str, dict]) -> list[dict]:
    assignments = payload.get("assignments")
    if not isinstance(assignments, dict):
        raise G3ReadinessError("dataset family payload has no assignments")
    groups: list[dict] = []
    for scenario_id in sorted(assignments):
        assignment = assignments[scenario_id]
        record = gt.get(scenario_id)
        if record is None:
            raise G3ReadinessError(f"ground truth missing for scenario {scenario_id!r}")
        if is_detection_excluded(record):
            continue
        split = assignment.get("split")
        if split not in ("dev", "test"):
            raise G3ReadinessError(f"{scenario_id}: unexpected family split {split!r}")
        label = record.get("label")
        if label not in ("attack", "benign"):
            raise G3ReadinessError(f"{scenario_id}: unsupported label {label!r}")
        groups.append(
            {
                "group_id": scenario_id,
                "attack_family": str(record.get("category") or ""),
                "label": label,
                "split": split,
            }
        )
    return groups


def readiness_from_dataset(
    dataset: Path, scenarios: Path, calibration: Path | None = None
) -> dict:
    payload = dataset_families.build_payload(dataset, scenarios)
    gt = load_ground_truth(dataset / "ground_truth")
    groups = _split_from_payload(payload, gt)
    calibration_summary: dict | None = None
    if calibration is None:
        # A dataset/family split has no calibration assignment. State that gap
        # explicitly instead of silently treating dev/test benign rows as calibration.
        blockers = ["no benign-only calibration split is present in this dataset"]
    else:
        # The manifest is the pre-registered calibration contract (protocol
        # S2/S2.1): benign-only, >=299, C1..C8 coverage, disjoint from
        # dev/test, frozen by entries_sha256. Validation failure is loud.
        from scripts.evaluation.g3_calibration import load_and_validate

        calibration_summary = load_and_validate(calibration, groups)
        manifest = json.loads(Path(calibration).read_text(encoding="utf-8"))
        groups = groups + [
            {
                "group_id": entry["scenario_id"],
                "attack_family": entry["family"],
                "label": "benign",
                "split": "calibration",
            }
            for entry in manifest["entries"]
        ]
    blockers = (
        ["no benign-only calibration split is present in this dataset"]
        if calibration is None
        else []
    ) + _blockers(groups)
    return {
        "schema": SCHEMA,
        "dataset": {
            "name": payload.get("dataset"),
            "path": str(Path(dataset).resolve()),
            "family_corpus_sha256": payload.get("scope", {}).get("corpus_sha256"),
            "license": "CC-BY-4.0 (data); Apache-2.0 OR MIT (code)",
        },
        "policy": {
            "calibration_benign_min": CALIBRATION_BENIGN_MIN,
            "test_benign_min": TEST_BENIGN_MIN,
            "test_attack_min": minimum_attack_total(),
            "test_attack_family_min": TEST_ATTACK_FAMILY_MIN,
            "family_tpr_interval_width_max": FAMILY_TPR_INTERVAL_WIDTH_MAX,
            "family_tpr_sample_size": family_sample_size_for_precision().get("n"),
            "test_attack_family_count_min": TEST_ATTACK_FAMILY_COUNT_MIN,
            "dev_attack_per_family_min": DEV_ATTACK_PER_FAMILY_MIN,
            "dev_attack_min": policy_dev_attack_min(),
            "dev_benign_min": DEV_BENIGN_MIN,
            "attack_family_source": "FuxiBench.category",
            "split_source": "dataset_families.py candidate dev/test split (not a frozen G3 split)",
        },
        "counts": _counts(groups),
        "attack_families": _family_rows(groups),
        "calibration": calibration_summary,
        "blockers": blockers,
        "status": "READY" if not blockers else "NOT_RUN",
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, required=True)
    parser.add_argument("--scenarios", type=Path, required=True)
    parser.add_argument("--calibration", type=Path, default=None,
                        help="optional pre-registered calibration manifest "
                             "(see scripts/evaluation/g3_calibration.py)")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        report = readiness_from_dataset(args.dataset, args.scenarios, args.calibration)
    except (G3ReadinessError, OSError, ValueError) as error:
        parser.error(str(error))
        return 2
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"status": report["status"], "blockers": len(report["blockers"]), "output": str(args.output)}))
    return 0 if report["status"] == "READY" else 3


if __name__ == "__main__":
    raise SystemExit(main())
