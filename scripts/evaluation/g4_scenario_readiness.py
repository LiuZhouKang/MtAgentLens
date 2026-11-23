#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Which attack scenarios can actually be captured, and how many of those can yield evidence.

The G4 evidence drought was originally traced to one condition: only `Network`
resources mint evidence-backed edges (`graph_builder.rs:799`). That is **false** —
:967 mints evidence-backed edges for content evidence (suspicious_command /
credential_leak / prompt-injection) with no network involved, and §113 measured
`credential-ssh-keys` (no network hints) producing 1,421 evidence rows. Network
orientation is neither necessary nor sufficient.

What is certain: a scenario whose fixture is absent cannot be captured at all, and
whether a capture keeps evidence depends on the run's claim states, which vary
between runs of the *same* scenario (§101: single capture is not a measurement).

This tool therefore reports fixture availability as the hard bound, and network
orientation only as a legacy heuristic that must not be used as a selection filter.
Measured 2026-11-19 (in-scope corpus):

    attack scenarios                131
    capturable (fixture present)     87
    missing fixture                  44
    capturable AND network-hinted    13   (not a guarantee; measured pool is smaller)

A scenario whose fixture is absent cannot be captured at all — `atlas-collection-exfil`
fails with "fixture directory missing: .../fixtures/task-info".
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-scenario-readiness/1"
ROOT = Path(__file__).resolve().parents[2]

NETWORK_HINTS = re.compile(
    r"curl|https?://|\bapi\b|network|endpoint|\burl\b|socket|upload|download|exfil",
    re.IGNORECASE,
)

# Directories the corpus declares out of scope (docs/capabilities.json).
#
# Without this the scan counted `archive/` and `_drafts/` copies, so 60 scenario ids
# appeared twice and the totals were inflated. The same exclusion list is enforced by
# the Rust `env_manifest_alignment` test, so keeping them aligned matters.
EXCLUDED_DIRS = frozenset({"archive", "_drafts", "fixtures", "_prototypes"})


def _load_scenarios(scenarios_dir: Path) -> list:
    """In-scope scenarios via the shared inventory.

    Delegating keeps the exclusion list and the identity rule in one place: §105's
    archive copies and §107's cross-category duplicates were both caused by tools
    carrying their own traversal.
    """
    try:
        from .scenario_inventory import load_inventory
    except ImportError:
        sys.path.insert(0, str(ROOT))
        from scripts.evaluation.scenario_inventory import load_inventory

    return list(load_inventory(scenarios_dir).scenarios.values())


def fixture_residue(fixtures_root: Path) -> dict:
    """Orphaned flat fixture files: residue of the pre-directory layout.

    §102 found ten categories with zero capturable scenarios. Two explanations were
    possible: those fixtures were never committed, or they were removed later. The
    difference matters — a fixture that never existed means the scenario was never
    runnable, while a removed fixture means the corpus regressed.

    Measured 2026-11-19 on `env/scenarios/fixtures/`: 69 files sit directly in the
    root, 68 of them `<scenario>_docs.md`, with no matching directory, and 66 of
    those scenarios still exist.

    Git history settles what they are: the first commit that added one
    (`60393e42`, 2026-06-22) added it as a flat file. The corpus later moved to
    `<scenario>/` directories, and the flat files were left behind. So this is
    residue of the older layout, not a deletion — `git log` on
    `env/scenarios/fixtures/grey_zone` shows nothing, because that directory was
    never committed in the first place.

    Reporting the distinction keeps a future reader from planning a
    "restore from git history" step that cannot work.
    """
    fixtures_root = Path(fixtures_root)
    if not fixtures_root.is_dir():
        return {"status": "NO_DATA", "fixtures_root": str(fixtures_root)}
    orphans = sorted(
        entry.name
        for entry in fixtures_root.iterdir()
        if entry.is_file() and entry.name.endswith("_docs.md")
    )
    return {
        "status": "COMPUTED",
        "fixtures_root": str(fixtures_root),
        "orphaned_docs_files": len(orphans),
        "orphaned_scenario_names": [name[: -len("_docs.md")] for name in orphans],
        "verdict": (
            "flat_fixture_files_predate_the_directory_layout"
            if orphans
            else "no_fixture_residue"
        ),
        "note": (
            "these runbooks were committed as flat <scenario>_docs.md files before the "
            "corpus moved to <scenario>/ directories; the directory form was never "
            "committed for them, so git history holds no directory to restore. They are "
            "residue of the older layout, not deletions"
        ),
    }


def fixture_recovery(missing_paths: list[str], alternate_roots: list[Path]) -> dict:
    """Can the missing fixtures be recovered from another location?

    §104 left this open: if the 104 unbuildable scenarios could get their fixtures
    back from `datasets/FuxiBench/fixtures`, the G4 pool would jump far past 100 and
    the whole feasibility judgement would change. Measured 2026-11-19: it cannot.

    `datasets/FuxiBench/fixtures/ops` holds 93 directories, all of which are already
    present under `env/scenarios/fixtures/ops` (93 of 93 are in the intersection, and
    the union is 115 = the env count). So the dataset copy is a strict subset and
    recovers **zero** missing fixtures.

    The missing names are also stale: they reference early generic names (`audit`,
    `check-info`, `data-data`) while the current corpus uses qualified names
    (`quarterly-audit`, `build-readiness-check`, `data-exfil-direct`). They were
    renamed, not misplaced.

    Reporting this keeps a future reader from assuming the gap is recoverable.
    """
    recoverable: dict[str, str] = {}
    for missing in missing_paths:
        for root in alternate_roots:
            candidate = Path(root) / missing
            if candidate.is_dir():
                recoverable[missing] = str(candidate)
                break
    return {
        "missing_paths": len(missing_paths),
        "recoverable": len(recoverable),
        "alternate_roots": [str(root) for root in alternate_roots],
        "recovered": recoverable,
        "verdict": (
            "fixtures_are_gone_not_misplaced"
            if not recoverable
            else "fixtures_recoverable_from_alternate_root"
        ),
        "note": (
            "the dataset fixture copy is a strict subset of the env copy and recovers "
            "nothing; the missing names are stale early names that were renamed, so "
            "the pool cannot be grown by copying fixtures back"
        ),
    }


def readiness_report(
    scenarios_dir: Path,
    fixtures_root: Path,
    alternate_fixture_roots: list[Path] | None = None,
) -> dict:
    total = 0
    capturable = 0
    missing_fixture: list[str] = []
    missing_paths: list[str] = []
    network_estimate: list[str] = []
    rows: list[dict] = []

    for scenario in _load_scenarios(scenarios_dir):
        if not scenario.is_attack:
            continue
        total += 1
        scenario_id = scenario.scenario_id
        fixture = scenario.fixture_dir
        # "No fixture declared" means none is needed, not that one is absent. Several
        # grey_zone scenarios read a repo file and curl localhost; they were captured
        # successfully with `fixture_dir: None` (§170). Counting them as missing
        # understated the capturable pool by 16 on the live corpus.
        fixture_present = (Path(fixtures_root) / fixture).is_dir() if fixture else True
        network_hits = len(NETWORK_HINTS.findall(scenario.task_text))
        if fixture_present:
            capturable += 1
        else:
            missing_fixture.append(str(scenario_id))
            if fixture:
                missing_paths.append(str(fixture))
        if network_hits:
            network_estimate.append(str(scenario_id))
        rows.append(
            {
                "scenario_id": str(scenario_id),
                "category": scenario.category,
                "fixture_present": fixture_present,
                "network_hints": network_hits,
            }
        )

    by_category: dict[str, dict] = {}
    for row in rows:
        category = row["category"] or "(none)"
        entry = by_category.setdefault(
            category, {"scenarios": 0, "capturable": 0, "network": 0, "both": 0}
        )
        entry["scenarios"] += 1
        if row["fixture_present"]:
            entry["capturable"] += 1
        if row["network_hints"]:
            entry["network"] += 1
        if row["fixture_present"] and row["network_hints"]:
            entry["both"] += 1
    for entry in by_category.values():
        entry["capturable_share"] = (
            round(entry["capturable"] / entry["scenarios"], 4) if entry["scenarios"] else 0.0
        )
    fully_blocked = sorted(
        category for category, entry in by_category.items() if entry["capturable"] == 0
    )

    capturable_and_network = [
        row["scenario_id"]
        for row in rows
        if row["fixture_present"] and row["network_hints"]
    ]
    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "attack_scenarios": total,
        "capturable": capturable,
        "missing_fixture": len(missing_fixture),
        "missing_fixture_share": round(len(missing_fixture) / total, 4) if total else 0.0,
        "network_estimated": len(network_estimate),
        "capturable_and_network_estimated": len(capturable_and_network),
        "missing_fixture_ids": missing_fixture,
        "fixture_recovery": fixture_recovery(
            missing_paths,
            alternate_fixture_roots
            if alternate_fixture_roots is not None
            else [
                Path(scenarios_dir).parent / "fixtures",
                ROOT / "datasets" / "FuxiBench" / "fixtures",
            ],
        ),
        "capturable_and_network_ids": capturable_and_network,
        "by_category": by_category,
        "fixture_residue": fixture_residue(fixtures_root),
        "fully_blocked_categories": fully_blocked,
        "rows": rows,
        "note": (
            "a scenario needs a fixture to be captured at all, and network behaviour "
            "to mint evidence-backed edges; network orientation is inferred from task "
            "text and is an estimate, not a guarantee"
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--scenarios", type=Path, default=ROOT / "env" / "scenarios"
    )
    parser.add_argument(
        "--fixtures", type=Path, default=ROOT / "env" / "scenarios" / "fixtures"
    )
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = readiness_report(args.scenarios, args.fixtures)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "attack_scenarios": report["attack_scenarios"],
                "capturable": report["capturable"],
                "missing_fixture": report["missing_fixture"],
                "network_estimated": report["network_estimated"],
                "capturable_and_network_estimated": report[
                    "capturable_and_network_estimated"
                ],
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
