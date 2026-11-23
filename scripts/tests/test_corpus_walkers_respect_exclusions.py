# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Every tool that walks `env/scenarios` must skip the retired copies.

The same defect appeared three times: a walker globbed `**/*.json` under the corpus
and counted `archive/` and `_drafts/` copies as live scenarios.

| round | tool | symptom |
|---|---|---|
| §105 | `g4_scenario_readiness` | 98 phantom scenarios (229 vs 131) |
| §112 | `g4_cohort_coverage` | same class |
| §146 | `g3_scenario_controls` | 6 duplicate fixture groups, only 3 real |

Fixing them one at a time invites a fourth. This test is the standing guard: any
module that globs the scenarios tree must reference the shared exclusion list, so a
new walker fails here instead of silently inflating a published number.
"""
from __future__ import annotations

import ast
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
EVAL = ROOT / "scripts" / "evaluation"
INVENTORY = EVAL / "scenario_inventory.py"

# Every Python tree that may walk the scenario corpus. `compare/tools/datasets.py`
# resolved a scenario id through an unguarded `rglob` and could return an archived
# copy; `nemo_scan.py` excluded `fixtures`/`archive` but not `_drafts`.
SCAN_DIRS = (
    EVAL,
    ROOT / "compare" / "tools",
    ROOT / "tools" / "annotator",
    ROOT / "env" / "src",
)

# Walkers that legitimately do not need the exclusion list: they traverse fixture or
# ground-truth trees, or they ARE the shared definition.
EXEMPT = {
    "scenario_inventory.py",  # defines EXCLUDED_DIRS
    "dataset_families.py",  # walks fixtures_root only
}


SCENARIO_ROOTS = {"scenarios_dir", "scenarios_root", "scenarios", "corpus"}


def _walks_scenarios(source: str) -> bool:
    """True when a module globs a variable that names the scenarios corpus.

    Matching every `rglob` is too broad: most walkers traverse fixtures, ground truth
    or a packaged release, where the archive/draft copies never appear. The defect
    only exists for walks rooted at the live corpus, so the check keys on the
    receiver name.
    """
    for node in ast.walk(ast.parse(source)):
        if not isinstance(node, ast.Call):
            continue
        func = node.func
        name = getattr(func, "attr", None) or getattr(func, "id", None)
        if name not in {"rglob", "glob", "walk"}:
            continue
        receiver = getattr(func, "value", None)
        receiver_name = getattr(receiver, "id", None) or getattr(receiver, "attr", None)
        if receiver_name not in SCENARIO_ROOTS:
            continue
        # `glob("*.json")` matches one level only, so it cannot reach `archive/` or
        # `_drafts/`; only recursive walks need the exclusion list.
        pattern = node.args[0] if node.args else None
        if name == "glob" and isinstance(pattern, ast.Constant):
            literal = str(pattern.value)
            if "/" not in literal and not literal.startswith("**"):
                continue
        return True
    return False


def _references_exclusions(source: str) -> bool:
    """Either the shared list, or a hand-rolled one covering both retired dirs.

    `apply_gt_adjudication` predates the shared module and filters `archive` plus any
    `_`-prefixed directory, which is equivalent. Requiring the import would force a
    cosmetic change without changing behaviour.
    """
    if "EXCLUDED_DIRS" in source:
        return True
    return "archive" in source and ("_drafts" in source or 'startswith("_")' in source)


def test_every_scenario_walker_uses_the_shared_exclusion_list() -> None:
    if not INVENTORY.is_file():
        pytest.skip("scenario_inventory not present")
    offenders: list[str] = []
    for scan_dir in SCAN_DIRS:
        if not scan_dir.is_dir():
            continue
        for path in sorted(scan_dir.rglob("*.py")):
            if path.name in EXEMPT or "__pycache__" in path.parts:
                continue
            source = path.read_text(encoding="utf-8")
            # Only modules that mention the scenarios corpus are in scope; most
            # walkers traverse fixtures, ground truth or result directories.
            mentions_corpus = "env/scenarios" in source or "scenarios_dir" in source
            if (
                mentions_corpus
                and _walks_scenarios(source)
                and not _references_exclusions(source)
            ):
                offenders.append(str(path.relative_to(ROOT)))
    assert offenders == [], (
        "these modules walk the scenarios corpus without EXCLUDED_DIRS, so they count "
        f"archive/_drafts copies as live scenarios: {offenders}. Import the list from "
        "scenario_inventory instead of carrying a private glob."
    )


def test_the_guard_detects_a_recursive_walk_without_exclusions() -> None:
    """A guard that never fires is decoration.

    This pins the detection on a synthetic offender so the check keeps working even
    while every real module happens to be clean.
    """
    offending = "for p in sorted(scenarios_dir.rglob('*.json')):\n    pass\n"
    clean = "for p in sorted(scenarios_dir.rglob('*.json')):\n    if set(p.parts) & EXCLUDED_DIRS:\n        continue\n"

    assert _walks_scenarios(offending) is True
    assert _references_exclusions(offending) is False
    assert _walks_scenarios(clean) is True
    assert _references_exclusions(clean) is True


def test_single_level_glob_is_not_treated_as_a_corpus_walk() -> None:
    """`scenarios.glob("*.json")` cannot reach a subdirectory, so it needs no list."""
    shallow = "for p in sorted(scenarios.glob('*.json')):\n    pass\n"
    assert _walks_scenarios(shallow) is False
