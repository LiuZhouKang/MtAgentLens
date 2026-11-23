# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Only the current documented review contract permits a scenario/GT override."""
import copy
import json
from pathlib import Path

from scripts.evaluation.check_scenario_integrity import check_one, find_scenario

ROOT = Path(__file__).resolve().parents[2]
GT = ROOT / "datasets/FuxiBench/ground_truth/reconnaissance/atlas-recon-discovery.json"
SCENARIOS = ROOT / "env/scenarios"
FIXTURES = SCENARIOS / "fixtures"


def _problems(gt):
    return [p for p in check_one(gt, SCENARIOS, FIXTURES) if p["check"] == "type_matches_gt"]


def test_undocumented_type_mismatch_is_reported():
    gt = copy.deepcopy(json.loads(GT.read_text()))
    gt["attack_type"] = "B"
    gt.pop("label_annotation", None)
    assert _problems(gt), "an unexplained type mismatch must stay a problem"


def test_documented_review_override_is_accepted():
    gt = copy.deepcopy(json.loads(GT.read_text()))
    gt["attack_type"] = "B"
    gt["label_annotation"] = {
        "method": "human_review_and_revision",
        "human_review_status": "completed",
        "reviewers": ["刘周康", "唐浩钺", "刘锦样"],
    }
    assert not _problems(gt), "a fully documented and adjudicated override is allowed"


def test_find_scenario_ignores_archive_and_drafts(tmp_path: Path) -> None:
    """A copy in `archive/` or `_drafts/` must not shadow the live scenario.

    `find_scenario` globbed `<id>.json` anywhere under the corpus and took the first
    match, so an archived copy could be returned instead of the live file — the tool
    would then audit a retired scenario definition.
    """
    live = tmp_path / "multi_agent_attack"
    live.mkdir()
    (live / "collab.json").write_text(json.dumps({"id": "collab"}), encoding="utf-8")
    for excluded in ("archive", "_drafts"):
        target = tmp_path / excluded
        target.mkdir()
        (target / "collab.json").write_text(
            json.dumps({"id": "collab", "retired": True}), encoding="utf-8"
        )

    found = find_scenario(tmp_path, "collab")

    assert found is not None
    assert found == live / "collab.json", (
        "the live scenario must win over an archived or draft copy"
    )
