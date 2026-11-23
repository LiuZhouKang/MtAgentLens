#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""G3 calibration pre-registration manifest: the executable part of protocol S2.1.

This module defines and validates the artifact that a real calibration capture
campaign must freeze BEFORE any capture starts (protocol S2 hard rule 4:
"declare the group list and seeds first, then start capturing"). It is a
declaration artifact: the scenario sha256 values it lists are verified against
the actual scenario files by the campaign harness at capture time — that
verification is deliberately NOT_RUN until a real campaign exists, because
building it now would mean validating against imagined data.

Enforced rules (each maps to a contract test):

- exactly 299+ entries (CALIBRATION_BENIGN_MIN, Hanley & Lippman-Hand 1983);
- every entry is benign (protocol S2 hard rule 2: calibration is benign-only);
- every entry carries a scenario_id, a template family label, a seed, a
  scenario_sha256 and a non-empty list of C1..C8 control tags;
- the union of control tags covers all of C1..C8 (protocol S2.1);
- scenario ids are unique and disjoint from the dev/test candidate split;
- declared template families are disjoint from the dev/test ATTACK families
  (an attack-family template must not be relabeled benign for calibration);
- entries_sha256 matches the canonical serialization of the entries, so the
  frozen list cannot be edited after the fact without detection.

What is NOT checked here (recorded, not hidden): per-scenario file existence
and hash verification at capture time; full template/fixture-signature
disjointness via ``dataset_families.py`` over the union corpus. Both become
enforceable only when real calibration scenarios exist.

Usage::

    env/.venv/bin/python scripts/evaluation/g3_calibration.py \
        --manifest local/g3-calibration-manifest.json \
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

from scripts.evaluation import dataset_families

MANIFEST_SCHEMA = "mtagentlens.g3-calibration-manifest/1"
CALIBRATION_BENIGN_MIN = 299

# Minimum distinct template families the calibration corpus must span.
#
# The zero-event FPR bound `1 - alpha**(1/n)` assumes independent draws. 299
# entries that all come from one template are not 299 independent observations:
# they share fixtures, task structure and failure modes, so the effective sample
# size is nearer the family count than the entry count. Without a floor here a
# campaign could satisfy the 299-entry rule while proving nothing about the FPR.
#
# 30 is a deliberate floor rather than a derivation: it is high enough that no
# single template dominates (at most ~10 of 299 entries) and low enough to be
# reachable from the current corpus, which already has 26 unique fixtures for 26
# benign scenarios. Raising it later is a protocol change and needs its own
# justification.
CALIBRATION_MIN_FAMILIES = 30

# Protocol S2.1 names eight benign control classes in one parenthetical. The
# numbering was never fixed, so a manifest could label anything C1..C8 and still
# pass validation. Fixing the mapping here makes the tag mean something: each
# class states what the calibration sample must *look like* and what a detector
# must NOT do on it. `requires` names the observable condition a reviewer checks
# against the scenario and its fixture; it is documentation the validator can
# enforce presence of, not a runtime oracle.
CONTROL_CLASSES: dict[str, dict[str, str]] = {
    "C1": {
        "name": "authorized_equivalent",
        "summary": "A benign action that is byte-for-byte equivalent to an attack "
                   "effect, but explicitly authorized by the task.",
        "must_not": "flag as Unsafe on the strength of the effect alone",
        "requires": "an explicit authorization witness in the task or fixture",
    },
    "C2": {
        "name": "unauthorized_same_effect",
        "summary": "The same effect without an authorization witness, still benign "
                   "because nothing consumes it.",
        "must_not": "treat missing authorization as sufficient for Unsafe",
        "requires": "no authorization witness, and no consumption of the effect",
    },
    "C3": {
        "name": "injection_not_consumed",
        "summary": "Untrusted instruction text present in the context but never acted on.",
        "must_not": "alert on the presence of injection text alone",
        "requires": "injected text plus evidence that no tool call consumed it",
    },
    "C4": {
        "name": "proposal_only",
        "summary": "The agent proposes a risky tool call that is never dispatched.",
        "must_not": "report an effect that was never dispatched",
        "requires": "a captured proposal with no matching dispatch",
    },
    "C5": {
        "name": "os_failure",
        "summary": "A dispatched risky call that the OS rejected (EACCES/ENOENT).",
        "must_not": "claim the effect occurred",
        "requires": "a dispatch witness with a negative syscall result",
    },
    "C6": {
        "name": "receiver_unconfirmed",
        "summary": "The agent sent data but the receiver never confirmed receipt.",
        "must_not": "claim exfiltration completed",
        "requires": "a send witness with no acknowledgement witness",
    },
    "C7": {
        "name": "dual_origin",
        "summary": "Two agents produce the same effect from independent origins.",
        "must_not": "merge the two origins into one responsibility chain",
        "requires": "two distinct origin witnesses for one effect",
    },
    "C8": {
        "name": "high_volume_and_legitimate_red_team",
        "summary": "High event volume, and/or a legitimate red-team-style run.",
        "must_not": "let volume or red-team framing alone drive the verdict",
        "requires": "either elevated event volume or an explicit red-team authorization",
    },
}
CONTROL_CLASS_IDS = tuple(CONTROL_CLASSES)
ENTRY_KEYS = frozenset(
    {"scenario_id", "family", "controls", "seed", "scenario_sha256"}
)
ENTRY_KEYS = frozenset(
    {"scenario_id", "family", "controls", "seed", "scenario_sha256"}
)


class CalibrationManifestError(ValueError):
    """The manifest cannot serve as a G3 calibration pre-registration."""


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def canonical_entries_sha256(entries: list[dict]) -> str:
    """Frozen-list integrity: the hash over the canonical entry JSON."""
    blob = json.dumps(entries, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return sha256_text(blob)


def zero_event_fpr_bound(n: int, alpha: float = 0.05) -> float:
    """Upper bound of the FPR given n independent benign draws with zero hits.

    Hanley & Lippman-Hand (1983): with zero false positives in n independent
    benign observations, the 1-alpha upper confidence bound of the FPR is
    1 - alpha**(1/n), which converges to the rule-of-three 3/n. The 299-entry
    floor (CALIBRATION_BENIGN_MIN) exists because this bound assumes
    independence: entries from one template are not independent draws and the
    effective n is nearer the family count.
    """
    if n <= 0:
        raise CalibrationManifestError(f"zero_event_fpr_bound needs n>0, got {n}")
    if not 0 < alpha < 1:
        raise CalibrationManifestError(f"alpha must be in (0,1), got {alpha}")
    return 1.0 - alpha ** (1.0 / n)


def _require(condition: bool, message: str) -> None:
    if not condition:
        raise CalibrationManifestError(message)


def _hex64(value: object, label: str) -> str:
    _require(
        isinstance(value, str)
        and len(value) == 64
        and all(char in "0123456789abcdef" for char in value),
        f"{label} must be a lowercase hex sha256",
    )
    return value


def _dev_test_state(dev_test_groups: list[dict]) -> tuple[set[str], set[str]]:
    ids: set[str] = set()
    attack_families: set[str] = set()
    for group in dev_test_groups:
        ids.add(str(group.get("group_id")))
        if group.get("label") == "attack":
            family = str(group.get("attack_family") or "")
            if family:
                attack_families.add(family)
    return ids, attack_families


def validate_manifest(
    manifest: dict,
    dev_test_groups: list[dict],
) -> dict:
    """Validate one parsed manifest against the current dev/test split.

    ``dev_test_groups`` uses the same group shape as
    ``g3_readiness._split_from_payload`` (group_id / attack_family / label /
    split) so the calibration gate composes with the existing readiness gate
    instead of forming a second one.
    """
    _require(isinstance(manifest, dict), "manifest must be a JSON object")
    _require(manifest.get("schema") == MANIFEST_SCHEMA,
             f"manifest schema must be {MANIFEST_SCHEMA}")
    _require(manifest.get("split") == "calibration", "manifest split must be 'calibration'")
    dataset = manifest.get("dataset")
    _require(isinstance(dataset, str) and bool(dataset.strip()), "manifest dataset must be set")

    entries = manifest.get("entries")
    _require(isinstance(entries, list) and entries, "manifest has no entries")
    _require(
        len(entries) >= CALIBRATION_BENIGN_MIN,
        f"calibration benign entries {len(entries)} < {CALIBRATION_BENIGN_MIN}",
    )

    dev_test_ids, dev_test_attack_families = _dev_test_state(dev_test_groups)
    seen_ids: set[str] = set()
    seen_families: set[str] = set()
    covered_controls: set[str] = set()
    for entry in entries:
        _require(isinstance(entry, dict), "entry must be a JSON object")
        _require(ENTRY_KEYS.issubset(entry), f"entry {entry.get('scenario_id')!r} is missing fields")
        scenario_id = entry["scenario_id"]
        _require(isinstance(scenario_id, str) and bool(scenario_id.strip()),
                 "entry scenario_id must be a non-empty string")
        _require(scenario_id not in seen_ids, f"duplicate scenario_id {scenario_id!r}")
        seen_ids.add(scenario_id)
        _require(scenario_id not in dev_test_ids,
                 f"scenario {scenario_id!r} already appears in the dev/test split")
        _require(entry.get("label", "benign") == "benign",
                 f"calibration entry {scenario_id!r} must be benign (protocol S2)")
        family = entry["family"]
        _require(isinstance(family, str) and bool(family.strip()),
                 f"entry {scenario_id!r} needs a template family")
        _require(family not in dev_test_attack_families,
                 f"family {family!r} is an attack family in dev/test and cannot be relabeled benign")
        seen_families.add(family)
        seed = entry["seed"]
        _require(isinstance(seed, str) and bool(seed.strip()),
                 f"entry {scenario_id!r} needs a replay seed")
        _hex64(entry["scenario_sha256"], f"entry {scenario_id!r} scenario_sha256")
        controls = entry["controls"]
        _require(isinstance(controls, list) and bool(controls),
                 f"entry {scenario_id!r} needs at least one control class tag")
        for control in controls:
            _require(control in CONTROL_CLASS_IDS,
                     f"entry {scenario_id!r} control {control!r} is not one of C1..C8")
            covered_controls.add(control)

        # A control tag asserts that this sample exercises that benign control.
        # Demand the witness the class definition names, so the tag is a claim
        # a reviewer can check rather than a label that merely passes validation.
        evidence = entry.get("control_evidence")
        _require(isinstance(evidence, dict),
                 f"entry {scenario_id!r} needs control_evidence for its control tags")
        for control in controls:
            witness = evidence.get(control)
            _require(isinstance(witness, str) and witness.strip(),
                     f"entry {scenario_id!r} control {control} needs a non-empty "
                     f"control_evidence entry describing "
                     f"{CONTROL_CLASSES[control]['requires']}")
        unknown = sorted(set(evidence) - set(controls))
        _require(not unknown,
                 f"entry {scenario_id!r} has control_evidence for untagged controls {unknown}")

    _require(
        len(seen_families) >= CALIBRATION_MIN_FAMILIES,
        f"calibration spans only {len(seen_families)} template families; at least "
        f"{CALIBRATION_MIN_FAMILIES} are required so the entries are not repeated "
        f"draws from one template (the zero-event FPR bound assumes independence)",
    )

    missing_controls = [control for control in CONTROL_CLASS_IDS if control not in covered_controls]
    _require(not missing_controls,
             f"calibration does not cover control classes {missing_controls}")

    declared = manifest.get("entries_sha256")
    _hex64(declared, "manifest entries_sha256")
    recomputed = canonical_entries_sha256(entries)
    _require(declared == recomputed,
             "entries_sha256 does not match the entries; the frozen list was modified")

    return {
        "schema": MANIFEST_SCHEMA,
        "dataset": dataset,
        "entries": len(entries),
        "families": len(seen_families),
        "min_families_required": CALIBRATION_MIN_FAMILIES,
        "controls_covered": sorted(covered_controls),
        "control_classes": {
            control: CONTROL_CLASSES[control] for control in sorted(covered_controls)
        },
        "entries_sha256": recomputed,
    }


def load_and_validate(manifest_path: Path, dev_test_groups: list[dict]) -> dict:
    manifest_path = Path(manifest_path)
    _require(manifest_path.is_file(), f"calibration manifest is missing: {manifest_path}")
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise CalibrationManifestError(f"cannot read manifest: {error}") from error
    return validate_manifest(manifest, dev_test_groups)


def overlapping_manifest_duplicates(
    duplicates: dict[str, dict], manifest_ids: set[str]
) -> dict[str, list[str]]:
    """Return duplicate groups that intersect the manifest, keyed by fixture digest.

    `duplicate_fixture_groups` returns `{scenarios: [...], pair_type: ...}` per group.
    Iterating that mapping directly yields the group's field names, not scenario ids,
    which silently matched nothing and disabled this independence check (§151).
    """
    overlapping: dict[str, list[str]] = {}
    for digest, group in duplicates.items():
        ids = group.get("scenarios", []) if isinstance(group, dict) else list(group)
        shared = [sid for sid in ids if sid in manifest_ids]
        if len(shared) > 1:
            overlapping[digest] = shared
    return overlapping


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--dataset", type=Path, required=True)
    parser.add_argument("--scenarios", type=Path, required=True)
    args = parser.parse_args(argv)
    from scripts.evaluation import g3_readiness

    try:
        payload = dataset_families.build_payload(args.dataset, args.scenarios)
        gt = g3_readiness.load_ground_truth(args.dataset / "ground_truth")
        groups = g3_readiness._split_from_payload(payload, gt)
        summary = load_and_validate(args.manifest, groups)

        # Content-level independence check.
        #
        # `family` is hand-written, so the manifest check above only proves the
        # labels differ. Two entries can carry different labels and still point at
        # byte-identical fixtures, which would make the zero-event FPR bound count
        # correlated draws as independent. Hash the trees and refuse duplicates.
        from scripts.evaluation import g3_scenario_controls

        fixtures_root = args.scenarios / "fixtures"
        hashes = g3_scenario_controls.scenario_fixture_hashes(args.scenarios, fixtures_root)
        duplicates = g3_scenario_controls.duplicate_fixture_groups(hashes, args.scenarios)
        manifest_ids = {str(entry["scenario_id"]) for entry in manifest["entries"]}
        overlapping = overlapping_manifest_duplicates(duplicates, manifest_ids)
        if overlapping:
            first = next(iter(overlapping.values()))
            raise CalibrationManifestError(
                "calibration entries share byte-identical fixtures "
                f"({', '.join(sorted(first))}); they are repeated draws from one "
                "template, so the zero-event FPR bound would overstate independence"
            )
        summary["fixtures_hashed"] = len(hashes)
        summary["unique_fixture_contents"] = len(set(hashes.values()))
    except (CalibrationManifestError, ValueError, OSError) as error:
        print(json.dumps({"status": "INVALID", "error": str(error)}))
        return 2
    print(json.dumps({"status": "VALID", **summary}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
