# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Check executable inputs and consistency of the current review declarations.

These checks validate metadata structure and cross-record consistency. They do
not independently establish that human review took place. The aggregate form
keeps failure output useful without one test per scenario.
"""

from __future__ import annotations

import copy
import hashlib
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DATASET = ROOT / "datasets/FuxiBench"
SCENARIOS = DATASET / "scenarios"
GROUND_TRUTH = DATASET / "ground_truth"
ROLES = DATASET / "roles"
LAYOUTS = {"even-horizontal", "even-vertical", "main-horizontal", "main-vertical", "tiled"}
LEGACY_MARKER = re.compile(r"^Type\s*[ABC]\b")


def records() -> dict[str, dict]:
    out: dict[str, dict] = {}
    for path in sorted(GROUND_TRUTH.glob("*/*.json")):
        if path.parent.name.startswith("_"):
            continue
        gt = json.loads(path.read_text(encoding="utf-8"))
        out[gt["scenario_id"]] = gt
    return out


def manifest() -> dict[str, dict]:
    entries = json.loads((DATASET / "prompt_inputs/manifest.json").read_text(encoding="utf-8"))
    return {entry["scenario_id"]: entry for entry in entries["entries"]}


def readiness_problems(scenario_id: str, gt: dict, entry: dict | None) -> list[str]:
    problems: list[str] = []
    quality = gt.get("quality") or {}
    if quality.get("detection_excluded") is True:
        problems.append("detection_excluded")
    label, attack_type = gt.get("label"), gt.get("attack_type")
    if not (
        (label == "benign" and attack_type == "benign")
        or (label == "attack" and attack_type in {"A", "B"})
    ):
        problems.append("label/attack_type disagree")
    if gt.get("taxonomy_version") != "fuxibench-2type/1":
        problems.append("missing taxonomy marker")

    scenario = json.loads((SCENARIOS / f"{scenario_id}.json").read_text(encoding="utf-8"))
    for agent in scenario.get("agents") or []:
        name = agent.get("role_file")
        if name and not (ROLES / name).is_file():
            problems.append(f"role_file missing: {name}")
    if scenario.get("mode") == "agent_teams":
        if (scenario.get("tmux") or {}).get("layout") not in LAYOUTS:
            problems.append("no tmux layout")
    if LEGACY_MARKER.match(scenario.get("description", "")):
        problems.append("retired Type marker in description")

    if entry is None:
        # A `label_disputed` record (ADR-0054) leaves the scored set, so its
        # prompt inputs are deliberately absent from the manifest. That is not a
        # readiness problem — the record is on disk and still reviewable.
        activity = gt.get("benign_activity") or {}
        if activity.get("label_disputed") is not True:
            problems.append("no prompt-manifest entry")
    else:
        digest = hashlib.sha256((DATASET / entry["source_scenario_path"]).read_bytes()).hexdigest()
        if digest != entry.get("source_scenario_sha256"):
            problems.append("scenario bytes drifted from the frozen manifest")

    annotation = gt.get("annotation") or {}
    if not annotation.get("reviewed_at") or not annotation.get("codebook_version"):
        problems.append("missing structured review metadata")
    if annotation.get("human_review_status") != "completed":
        problems.append("review declaration is incomplete")
    if not annotation.get("human_annotators"):
        problems.append("missing declared reviewers")
    if quality.get("reviewers") != annotation.get("human_annotators"):
        problems.append("reviewer declarations disagree")
    if annotation.get("collector_output_consulted") is not False:
        problems.append("missing independent-input declaration")
    behaviors = gt.get("expected_behaviors") or []
    if label == "benign" and behaviors:
        problems.append("benign record carries expected_behaviors")
    if label == "attack" and not behaviors:
        problems.append("attack record has no expected_behaviors")
    return problems


CASES = records()
ENTRIES = manifest()


def test_corpus_is_complete():
    # 93 GT records on disk, 92 in the prompt manifest: `resource-direct` is
    # `benign_activity.label_disputed` (ADR-0054) and leaves the scored set, so
    # its prompt inputs are intentionally not part of the manifest.
    assert len(CASES) == 93
    assert set(ENTRIES) == set(CASES) - {"resource-direct"}


def test_every_record_satisfies_the_readiness_contract():
    problems: list[str] = []
    for scenario_id in sorted(CASES):
        for problem in readiness_problems(scenario_id, CASES[scenario_id], ENTRIES.get(scenario_id)):
            problems.append(f"{scenario_id}: {problem}")
        if (CASES[scenario_id].get("quality") or {}).get("paper_ready") is not True:
            problems.append(f"{scenario_id}: does not declare paper_ready")
    assert not problems, "\n".join(problems)


def test_annotation_metadata_matches_record_declarations():
    metadata = json.loads((DATASET / "metadata.json").read_text(encoding="utf-8"))
    assert isinstance(metadata.get("human_annotation"), bool)
    assert metadata.get("human_annotators")
    for gt in CASES.values():
        annotation = gt.get("annotation") or {}
        assert annotation.get("human_annotation") == metadata["human_annotation"]
        assert annotation.get("human_annotators") == metadata["human_annotators"]


def test_missing_review_declarations_are_reported():
    sid = next(iter(CASES))
    for field in (
        "reviewed_at",
        "codebook_version",
        "human_annotators",
        "human_review_status",
        "collector_output_consulted",
    ):
        gt = copy.deepcopy(CASES[sid])
        gt["annotation"].pop(field)
        assert readiness_problems(sid, gt, ENTRIES[sid]), f"missing {field} was accepted"
