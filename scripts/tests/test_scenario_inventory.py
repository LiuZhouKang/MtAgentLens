# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the shared scenario definition.

Two rounds produced wrong counts because each tool decided for itself what a scenario
is (§105 archive copies, §107 cross-category duplicates). This module is the single
definition those tools now import, so its rules need to be pinned.
"""
from __future__ import annotations

import json
from pathlib import Path

from scripts.evaluation.scenario_inventory import (
    EXCLUDED_DIRS,
    load_inventory,
    traced_scenarios,
)


def _scenario(root: Path, name: str, **overrides) -> None:
    payload = {
        "id": name,
        "category": "c2_backdoor",
        "fixture_dir": "ops/x",
        "agents": [{"task": "do the thing"}],
    }
    payload.update(overrides)
    root.mkdir(parents=True, exist_ok=True)
    (root / f"{name}.json").write_text(json.dumps(payload), encoding="utf-8")


def test_identity_is_the_id_field_not_the_path(tmp_path: Path) -> None:
    """The same id under two categories is one scenario; the duplicate is recorded."""
    _scenario(tmp_path / "c2_backdoor", "shared")
    _scenario(tmp_path / "prompt_injection", "shared")

    inventory = load_inventory(tmp_path)

    assert len(inventory.scenarios) == 1
    assert "shared" in inventory.duplicates
    assert len(inventory.duplicates["shared"]) == 2, (
        "the duplicate must be recorded rather than silently dropped"
    )


def test_excluded_directories_never_contribute(tmp_path: Path) -> None:
    """`archive/`, `_drafts/`, `_prototypes/`, `fixtures/` are out of scope."""
    _scenario(tmp_path / "c2_backdoor", "real")
    for excluded in EXCLUDED_DIRS:
        _scenario(tmp_path / excluded, f"copy-in-{excluded.strip('_')}")

    inventory = load_inventory(tmp_path)
    assert list(inventory.scenarios) == ["real"]


def test_benign_and_attack_partition_every_scenario(tmp_path: Path) -> None:
    _scenario(tmp_path / "c2_backdoor", "attack-one")
    _scenario(tmp_path / "benign", "benign-one", category="benign")

    inventory = load_inventory(tmp_path)
    assert [s.scenario_id for s in inventory.attack()] == ["attack-one"]
    assert [s.scenario_id for s in inventory.benign()] == ["benign-one"]
    assert inventory.uncategorised() == []


def test_uncategorised_scenarios_are_visible_not_silently_counted(tmp_path: Path) -> None:
    """Excluding them from `attack()` is safe only if the caller can see them."""
    _scenario(tmp_path / "misc", "no-category", category=None)

    inventory = load_inventory(tmp_path)
    assert inventory.attack() == []
    assert [s.scenario_id for s in inventory.uncategorised()] == ["no-category"]


def test_non_scenario_json_is_skipped(tmp_path: Path) -> None:
    """Manifests and arrays live alongside scenario files."""
    _scenario(tmp_path / "c2_backdoor", "real")
    (tmp_path / "manifest.json").write_text(json.dumps(["a", "b"]), encoding="utf-8")
    (tmp_path / "broken.json").write_text("{not json", encoding="utf-8")

    inventory = load_inventory(tmp_path)
    assert list(inventory.scenarios) == ["real"]


def test_traced_scenarios_deduplicate_across_categories(tmp_path: Path) -> None:
    """A name under two attack categories is one traced scenario (§107)."""
    for category, names in (
        ("c2_backdoor", ["shared", "only-here"]),
        ("prompt_injection", ["shared"]),
        ("benign", ["benign-run"]),
    ):
        for name in names:
            target = tmp_path / category / name
            target.mkdir(parents=True)
            (target / "events.jsonl").write_text("{}\n", encoding="utf-8")

    traced = traced_scenarios(tmp_path)
    assert traced == {"shared", "only-here"}, "benign runs must not be counted as attacks"


def test_missing_root_yields_an_empty_inventory(tmp_path: Path) -> None:
    inventory = load_inventory(tmp_path / "absent")
    assert inventory.scenarios == {}
    assert traced_scenarios(tmp_path / "absent") == set()
