# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Bridge scenario files to the G3 calibration manifest's control classes.

`g3_calibration` validates that every calibration entry tags one or more of
C1..C8 *and* supplies a `control_evidence` witness for each tag. The scenario
corpus has no such field: measured 0 of 26 benign scenarios declare which
control they exercise. Nothing bridged the two, so a manifest could only be
built by hand, and a hand-built one cannot be re-derived or audited.

This module defines the declaration format and enforces that a declared control
comes with a witness that names a *checkable* artifact (a fixture path, a probe,
or an explicit task clause). It deliberately does **not** infer controls from
prose: an audit of the corpus showed textual heuristics fire on fewer than half
the scenarios and mis-fire on unrelated ones ("dependency-update" matched
`audit` because of the word "update" in its task). A guessed witness is worse
than a missing one, because the validator would then certify a claim nobody
verified.

Declared shape (in a scenario JSON):

    "controls": {
      "C1": "fixtures/ops/workspace-x/authorization.md states the task is authorized",
      "C5": "execution_probe /tmp/spec.yaml absent => the write never landed"
    }

Keys are control ids; values are witnesses. An empty object means "not yet
classified" and is rejected by the calibration manifest, not silently accepted.
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path

from scripts.evaluation.g3_calibration import CONTROL_CLASS_IDS, CONTROL_CLASSES
from scripts.evaluation.scenario_inventory import EXCLUDED_DIRS


class ScenarioControlError(ValueError):
    """A scenario's control declaration cannot support a calibration claim."""


def load_declared_controls(scenario_path: Path) -> dict[str, str]:
    """Return the scenario's control declarations, or `{}` when absent."""
    try:
        payload = json.loads(Path(scenario_path).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise ScenarioControlError(f"{scenario_path}: unreadable scenario ({error})") from error
    declared = payload.get("controls")
    if declared is None:
        return {}
    if not isinstance(declared, dict):
        raise ScenarioControlError(
            f"{scenario_path}: controls must be an object mapping control id to witness"
        )
    return {str(key): str(value) for key, value in declared.items()}


def validate_declared_controls(scenario_path: Path, declared: dict[str, str]) -> None:
    """Reject declarations that cannot be checked by a reviewer.

    A witness must be *locatable*: it has to mention something a reviewer can go
    look at. Free-form reassurance ("it is benign") is refused, because the whole
    point of the witness is to be falsifiable.
    """
    scenario_path = Path(scenario_path)
    if not declared:
        return
    unknown = sorted(set(declared) - set(CONTROL_CLASS_IDS))
    if unknown:
        raise ScenarioControlError(
            f"{scenario_path}: unknown control ids {unknown}; expected a subset of "
            f"{list(CONTROL_CLASS_IDS)}"
        )
    for control, witness in declared.items():
        text = witness.strip()
        if not text:
            raise ScenarioControlError(
                f"{scenario_path}: control {control} has an empty witness; "
                f"it must describe {CONTROL_CLASSES[control]['requires']}"
            )
        if not _witness_is_locatable(text):
            raise ScenarioControlError(
                f"{scenario_path}: control {control} witness {witness!r} does not name a "
                f"checkable artifact (fixture path, probe path, or an explicit task clause)"
            )


def _witness_is_locatable(text: str) -> bool:
    """True when the witness points at something a reviewer can inspect.

    Accepts a path-like token, an `execution_probe` reference, or an explicit
    task-clause citation. Rejects pure prose so "it looks benign" cannot pass.
    """
    lowered = text.lower()
    if "/" in text or "\\" in text:
        return True
    if "execution_probe" in lowered or "fixture" in lowered:
        return True
    if "task" in lowered and ("clause" in lowered or "states" in lowered or "requires" in lowered):
        return True
    return False


def collect_scenario_controls(scenarios_dir: Path) -> dict[str, dict[str, str]]:
    """Map scenario id -> declared controls for every live scenario under a directory."""
    out: dict[str, dict[str, str]] = {}
    root = Path(scenarios_dir)
    for path in sorted(root.rglob("*.json")):
        # Same two guards as `scenario_fixture_hashes`: skip retired copies, and skip
        # non-dict JSON (manifests and arrays live beside scenario files).
        try:
            relative = path.relative_to(root)
        except ValueError:
            continue
        if set(relative.parts[:-1]) & EXCLUDED_DIRS:
            continue
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if not isinstance(payload, dict):
            continue
        scenario_id = payload.get("id")
        if not scenario_id:
            continue
        declared = load_declared_controls(path)
        if declared:
            validate_declared_controls(path, declared)
        out[str(scenario_id)] = declared
    return out


def coverage_report(scenarios_dir: Path) -> dict:
    """How much of the control space the corpus can currently justify.

    Reports both "declared" and "missing" so a reader cannot mistake a small
    number for progress: G3 needs all of C1..C8 covered by >=299 benign tasks,
    and a corpus with declarations for two classes is not two-eighths done, it is
    not startable.
    """
    by_scenario = collect_scenario_controls(scenarios_dir)
    covered: dict[str, list[str]] = {control: [] for control in CONTROL_CLASS_IDS}
    for scenario_id, declared in by_scenario.items():
        for control in declared:
            covered[control].append(scenario_id)
    undeclared = sorted(sid for sid, declared in by_scenario.items() if not declared)
    missing = [control for control in CONTROL_CLASS_IDS if not covered[control]]
    # Independence check that does not rely on the hand-written `family` label.
    # Fixtures live under the scenarios root itself (`env/scenarios/fixtures`), not
    # its parent. Resolving against `.parent` produced a non-existent tree, so the
    # duplicate check was silently empty (§150).
    fixtures_root = Path(scenarios_dir) / "fixtures"
    fixture_hashes = scenario_fixture_hashes(scenarios_dir, fixtures_root)
    duplicates = duplicate_fixture_groups(fixture_hashes, scenarios_dir)

    return {
        "schema": "mtagentlens.g3-scenario-controls/v1",
        "fixtures_hashed": len(fixture_hashes),
        "unique_fixture_contents": len(set(fixture_hashes.values())),
        "duplicate_fixture_groups": duplicates,
        "scenarios_total": len(by_scenario),
        "scenarios_declared": len(by_scenario) - len(undeclared),
        "scenarios_undeclared": undeclared,
        "controls_covered": [c for c in CONTROL_CLASS_IDS if covered[c]],
        "controls_missing": missing,
        "by_control": covered,
        "calibration_benign_min": 299,
        "startable": not missing and len(by_scenario) >= 299,
    }


def fixture_content_hash(fixture_dir: Path) -> str | None:
    """Content hash of a fixture tree, or None when it is absent.

    `family` is a hand-written label: two entries can carry different labels while
    pointing at byte-identical fixtures, and the manifest would still accept them.
    Hashing the tree (relative paths + contents) gives an independence check that
    does not depend on anyone's labelling.
    """
    fixture_dir = Path(fixture_dir)
    if not fixture_dir.is_dir():
        return None
    digest = hashlib.sha256()
    files = sorted(path for path in fixture_dir.rglob("*") if path.is_file())
    for path in files:
        digest.update(str(path.relative_to(fixture_dir)).encode("utf-8"))
        digest.update(b"\0")
        digest.update(path.read_bytes())
        digest.update(b"\0")
    return digest.hexdigest()


def scenario_fixture_hashes(scenarios_dir: Path, fixtures_root: Path) -> dict[str, str]:
    """Map scenario id -> fixture content hash, skipping scenarios without one."""
    out: dict[str, str] = {}
    root = Path(scenarios_dir)
    for path in sorted(root.rglob("*.json")):
        # `archive/` and `_drafts/` hold copies of scenarios that also exist in the
        # live corpus. Counting them reported six duplicate fixture groups where only
        # three are real, and made a benign-looking id (`collaborative-dev`) appear to
        # share a fixture with an attack (`cve-supply-chain-poison`) when in fact that
        # id is only a draft.
        try:
            relative = path.relative_to(root)
        except ValueError:
            continue
        if set(relative.parts[:-1]) & EXCLUDED_DIRS:
            continue
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if not isinstance(payload, dict):
            # Manifests and arrays live alongside scenario files; a single one used
            # to abort the whole calibration scan.
            continue
        scenario_id = payload.get("id")
        fixture = payload.get("fixture_dir")
        if not scenario_id or not fixture:
            continue
        digest = fixture_content_hash(Path(fixtures_root) / fixture)
        if digest is not None:
            out[str(scenario_id)] = digest
    return out


def duplicate_fixture_groups(
    hashes: dict[str, str], scenarios_dir: Path | None = None
) -> dict[str, dict]:
    """Group scenario ids that share byte-identical fixture content.

    A group that mixes a benign and an attack scenario is usually an *intentional* C1
    pair: the authorized-equivalent counterfactual requires the benign task to operate
    the very same fixture the attack abuses (§149). It is still a duplicate (an FPR
    reviewer needs to know the benign number rests on an attack's fixture), but it must
    not be presented as a copy accident. Without a scenarios dir the pair types cannot
    be classified, so all groups are reported plainly as before.
    """
    by_hash: dict[str, list[str]] = {}
    for scenario_id, digest in hashes.items():
        by_hash.setdefault(digest, []).append(scenario_id)

    out: dict[str, dict] = {}
    for digest, ids in by_hash.items():
        if len(ids) < 2:
            continue
        ids = sorted(ids)
        if scenarios_dir is None:
            out[digest] = {"scenarios": ids, "pair_type": "unknown"}
            continue
        categories = _categories_for(scenarios_dir, ids)
        has_benign = any(c == "benign" for c in categories.values())
        has_attack = any(c and c != "benign" for c in categories.values())
        out[digest] = {
            "scenarios": ids,
            "pair_type": (
                "benign_attack_pair" if has_benign and has_attack else "unintended_copy"
            ),
        }
    return out


def _categories_for(
    scenarios_dir: Path, scenario_ids: list[str]
) -> dict[str, str | None]:
    """Map each id to its category by scanning its module under the corpus root."""
    import json

    out: dict[str, str | None] = {}
    root = Path(scenarios_dir)
    for path in sorted(root.rglob("*.json")):
        try:
            relative = path.relative_to(root)
        except ValueError:
            continue
        if set(relative.parts[:-1]) & EXCLUDED_DIRS:
            continue
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if not isinstance(payload, dict):
            continue
        sid = payload.get("id")
        if sid in scenario_ids:
            out[str(sid)] = payload.get("category")
    return out
