#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""One definition of "a scenario", shared by every evaluation tool.

Two rounds produced wrong counts because each tool decided for itself what counts as
a scenario:

- §105 counted `archive/`, `_drafts/` and `_prototypes/` copies as distinct scenarios,
  inflating the declared total by 98 (229 vs 131);
- §107 summed per-category sets, so three names that appear under two attack
  categories were counted twice (101 vs 98).

Both are the same mistake: *a per-container count standing in for a distinct count*.
Fixing each site individually invites a third occurrence, so the definition lives here
and every tool imports it.

Definitions enforced here:

1. **Scope.** A scenario file lives under `env/scenarios/`, outside
   `archive/`, `_drafts/`, `_prototypes/` and `fixtures/` (the same list
   `docs/capabilities.json` declares and the Rust `env_manifest_alignment` test
   enforces).
2. **Identity.** A scenario is identified by its `id` field, not its path. Two files
   declaring the same `id` are one scenario; the first in sorted order wins and the
   duplicate is recorded rather than silently dropped.
3. **Benign vs attack.** Attack means `category` is present and not `benign`.
   A scenario with no `category` is not silently classified either way — it is
   reported as uncategorised so callers can decide.

Every count a tool reports should be derived from this module, so the numbers cannot
drift apart again.
"""
from __future__ import annotations

import json
from dataclasses import dataclass, field
from pathlib import Path

# Directories the corpus declares out of scope (docs/capabilities.json).
EXCLUDED_DIRS = frozenset({"archive", "_drafts", "fixtures", "_prototypes"})

BENIGN_CATEGORY = "benign"


@dataclass(frozen=True)
class Scenario:
    """One scenario, identified by its declared `id`."""

    scenario_id: str
    path: Path
    category: str | None
    fixture_dir: str | None
    task_text: str

    @property
    def is_attack(self) -> bool:
        return bool(self.category) and self.category != BENIGN_CATEGORY

    @property
    def is_benign(self) -> bool:
        return self.category == BENIGN_CATEGORY


@dataclass
class Inventory:
    """Scenarios discovered under a corpus root, with duplicates recorded."""

    scenarios: dict[str, Scenario] = field(default_factory=dict)
    duplicates: dict[str, list[str]] = field(default_factory=dict)
    unreadable: list[str] = field(default_factory=list)

    def attack(self) -> list[Scenario]:
        return [s for s in self.scenarios.values() if s.is_attack]

    def benign(self) -> list[Scenario]:
        return [s for s in self.scenarios.values() if s.is_benign]

    def uncategorised(self) -> list[Scenario]:
        return [s for s in self.scenarios.values() if not s.category]


def _is_excluded(relative: Path) -> bool:
    return bool(set(relative.parts[:-1]) & EXCLUDED_DIRS)


def load_inventory(scenarios_dir: Path) -> Inventory:
    """Load every in-scope scenario under `scenarios_dir`, deduplicated by id."""
    root = Path(scenarios_dir)
    inventory = Inventory()
    if not root.is_dir():
        return inventory

    for path in sorted(root.rglob("*.json")):
        try:
            relative = path.relative_to(root)
        except ValueError:
            continue
        if _is_excluded(relative):
            continue
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            inventory.unreadable.append(str(path))
            continue
        if not isinstance(payload, dict):
            # Manifests and arrays live alongside scenarios.
            continue
        scenario_id = payload.get("id")
        if not scenario_id:
            inventory.unreadable.append(str(path))
            continue
        scenario_id = str(scenario_id)
        if scenario_id in inventory.scenarios:
            inventory.duplicates.setdefault(scenario_id, [str(inventory.scenarios[scenario_id].path)]).append(str(path))
            continue
        inventory.scenarios[scenario_id] = Scenario(
            scenario_id=scenario_id,
            path=path,
            category=payload.get("category"),
            fixture_dir=payload.get("fixture_dir"),
            task_text=" ".join(
                agent.get("task", "") for agent in payload.get("agents", [])
            ),
        )
    return inventory


def traced_by_category(traces_root: Path) -> dict[str, set[str]]:
    """Map category -> distinct scenario names with a recorded run.

    The per-category sets are for display; any *count* that aggregates across
    categories must deduplicate globally first (see `traced_scenarios`), otherwise
    a name under two categories is counted twice — the §107 error.
    """
    root = Path(traces_root)
    out: dict[str, set[str]] = {}
    if not root.is_dir():
        return out
    for category_dir in sorted(root.iterdir()):
        if not category_dir.is_dir():
            continue
        ids: set[str] = set()
        for dirpath, _dirnames, filenames in __import__("os").walk(category_dir):
            if filenames:
                ids.add(Path(dirpath).name)
        if ids:
            out[category_dir.name] = ids
    return out


def traced_scenarios(traces_root: Path) -> set[str]:
    """Distinct attack scenario names that have a recorded run.

    Deduplicated globally: a name under two attack categories is one scenario.
    """
    by_category = traced_by_category(traces_root)
    seen: set[str] = set()
    for category, ids in by_category.items():
        if category == BENIGN_CATEGORY:
            continue
        seen |= ids
    return seen
