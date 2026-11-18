# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Multi-agent scenarios must declare their tmux layout in the current shape.

The loader reads ``raw["tmux"]["layout"]``; a top-level ``tmux_layout`` string is
the retired v1 shape and is silently ignored. Keep this as one aggregate check:
a failure must name every offending scenario, but the default test output must
not grow with the corpus size.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCENARIOS = ROOT / "datasets/FuxiBench/scenarios"
LAYOUTS = {"even-horizontal", "even-vertical", "main-horizontal", "main-vertical", "tiled"}


def scenarios() -> list[tuple[Path, dict]]:
    return [
        (path, json.loads(path.read_text(encoding="utf-8")))
        for path in sorted(SCENARIOS.glob("*.json"))
    ]


def test_scenario_layouts_use_the_current_shape():
    records = scenarios()
    assert len(records) == 93, "the frozen scenario corpus is incomplete"

    problems: list[str] = []
    for path, scenario in records:
        if "tmux_layout" in scenario:
            problems.append(f"{path.name}: top-level tmux_layout is retired")
        if scenario.get("mode") != "agent_teams":
            continue
        layout = (scenario.get("tmux") or {}).get("layout")
        if layout not in LAYOUTS:
            problems.append(f"{path.name}: unsupported tmux layout {layout!r}")

    assert not problems, "\n".join(problems)
