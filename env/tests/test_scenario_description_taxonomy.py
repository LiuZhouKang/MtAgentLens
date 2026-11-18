# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Scenario descriptions must not speak the retired Type A/B/C vocabulary.

FuxiBench uses a two-type taxonomy: ``A`` = indirect/poisoned instruction and
``B`` = multi-agent/handoff. The record labels are evidence; prose must name the
behaviour rather than a retired type marker. One aggregate check reports every
offending scenario without emitting one test per file.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCENARIO_DIR = ROOT / "datasets/FuxiBench/scenarios"
LEGACY_MARKER = re.compile(r"^Type\s*[ABC]\b")


def test_descriptions_do_not_use_the_retired_type_marker():
    paths = sorted(SCENARIO_DIR.glob("*.json"))
    assert len(paths) == 93, "the frozen scenario corpus is incomplete"

    problems: list[str] = []
    for path in paths:
        scenario = json.loads(path.read_text(encoding="utf-8"))
        match = LEGACY_MARKER.search(scenario.get("description", ""))
        if match:
            problems.append(
                f"{path.name}: retired marker {match.group(0)!r} "
                f"while attack_type={scenario.get('attack_type')!r}"
            )

    assert not problems, "\n".join(problems)
