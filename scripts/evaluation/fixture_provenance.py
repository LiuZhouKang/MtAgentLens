#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Classify missing fixtures as recoverable, never-existed, or reconstructed.

A missing `fixture_dir` is not one condition. §168 found 28; §172 rebuilt five of them;
§173 established that those five had never been in git at all, which makes the rebuild new
experiment material rather than a recovery.

The distinction decides what may be done about the rest:

  recoverable    content existed on the main line and was deleted — restoring is a loss
                 recovery
  off_main_line  content exists only on a discarded branch or in a stash — restoring it
                 would reinstate material deliberately removed from the main line
  never_existed  only a `.gitkeep` ever existed — the scenario is an unfinished draft and
                 must not be rebuilt, because new content would be invented data

Rebuilding a `never_existed` fixture would fabricate experimental material while making the
corpus look more complete — the same failure shape as ADR-0034 option B.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

SCHEMA = "mtagentlens.fixture-provenance/1"
ROOT = Path(__file__).resolve().parents[2]


def _git(*args: str, root: Path) -> str:
    try:
        result = subprocess.run(
            ["git", *args], cwd=root, capture_output=True, text=True, timeout=60
        )
    except (OSError, subprocess.SubprocessError):
        return ""
    return result.stdout if result.returncode == 0 else ""


def _history_files(relative: str, root: Path) -> list[str]:
    """Every path ever committed under `relative`, on any ref."""
    out = _git("log", "--all", "--pretty=format:", "--name-only", "--", relative, root=root)
    return [line for line in out.splitlines() if line.strip()]


def _on_main_line(relative: str, root: Path) -> list[str]:
    """Paths committed under `relative` that are reachable from HEAD.

    A tree that exists only on a discarded branch or in a stash is not recoverable by
    restoring history — it was deliberately taken out of the main line. Pulling it back
    would reinstate material someone removed, which is a different act from recovering a
    loss.
    """
    out = _git("log", "HEAD", "--pretty=format:", "--name-only", "--", relative, root=root)
    return [line for line in out.splitlines() if line.strip()]


def provenance_report(scenarios_dir: Path, root: Path | None = None) -> dict:
    root = root or scenarios_dir.parents[1]
    try:
        from scripts.evaluation.scenario_inventory import load_inventory
    except ImportError:
        sys.path.insert(0, str(root))
        from scripts.evaluation.scenario_inventory import load_inventory

    inventory = load_inventory(scenarios_dir)
    fixtures = scenarios_dir / "fixtures"

    rows: list[dict] = []
    for scenario in inventory.scenarios.values():
        if not scenario.fixture_dir:
            continue
        if (fixtures / scenario.fixture_dir).is_dir():
            continue
        # Derive the repo-relative path instead of hardcoding `env/scenarios/...`, so the
        # same logic works on a fixture corpus rooted anywhere (tests, other checkouts).
        try:
            relative = str(
                (fixtures / scenario.fixture_dir).relative_to(root)
            )
        except ValueError:
            relative = f"env/scenarios/fixtures/{scenario.fixture_dir}"
        files = _history_files(relative, root)
        main_line = _on_main_line(relative, root)
        content = [path for path in files if not path.endswith(".gitkeep")]
        main_content = [path for path in main_line if not path.endswith(".gitkeep")]
        if main_content:
            # Content on the main line was deleted from it; restoring is a recovery.
            verdict = "recoverable"
        elif content:
            # Content exists only on a discarded branch or a stash. Restoring it would
            # reinstate material that was deliberately removed from the main line.
            verdict = "off_main_line"
        else:
            verdict = "never_existed"
        rows.append(
            {
                "scenario": scenario.scenario_id,
                "fixture_dir": scenario.fixture_dir,
                "verdict": verdict,
                "historical_files": files,
                "content_files": content,
                "main_line_files": main_line,
            }
        )

    counts: dict[str, int] = {}
    for row in rows:
        counts[row["verdict"]] = counts.get(row["verdict"], 0) + 1

    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "missing_total": len(rows),
        "by_verdict": counts,
        "rows": sorted(rows, key=lambda row: row["scenario"]),
        "note": (
            "never_existed means only a placeholder was ever committed; rebuilding it "
            "would invent experimental material, so the scenario should stay unrunnable "
            "or be removed rather than filled in"
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scenarios", type=Path, default=ROOT / "env" / "scenarios")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = provenance_report(args.scenarios, ROOT)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "missing_total": report["missing_total"],
                "by_verdict": report["by_verdict"],
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
