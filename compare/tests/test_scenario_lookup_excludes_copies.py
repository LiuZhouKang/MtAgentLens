"""Scenario lookup must not resolve to a retired copy.

`FrozenDatasetAdapter._scenario_path_for` globbed `<id>.json` anywhere under the
corpus and took the first match, so an `archive/` or `_drafts/` copy could win over
the live definition. Every published dataset number is derived from these lookups, so
resolving to a retired file silently changes what was measured.

This is the same defect class as `scripts/evaluation` §105/§112/§146.
"""
from __future__ import annotations

import json
from pathlib import Path

from compare.tools.datasets import FrozenDatasetAdapter


def _adapter(tmp_path: Path) -> FrozenDatasetAdapter:
    dataset = tmp_path / "FuxiBench"
    for name in ("scenarios", "fixtures", "ground_truth", "traces"):
        (dataset / name).mkdir(parents=True)
    return FrozenDatasetAdapter(dataset_dir=dataset)


def _write(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload), encoding="utf-8")


def test_live_scenario_wins_over_an_archived_copy(tmp_path: Path) -> None:
    adapter = _adapter(tmp_path)
    live = adapter.scenarios_dir / "multi_agent_attack" / "collab.json"
    _write(live, {"id": "collab", "live": True})
    for retired in ("archive", "_drafts"):
        _write(
            adapter.scenarios_dir / retired / "collab.json",
            {"id": "collab", "live": False},
        )

    resolved = adapter._scenario_path_for("collab")

    assert resolved == live, (
        "a retired copy must never shadow the live scenario; the adapter would then "
        "measure a definition nobody runs"
    )


def test_archived_copy_is_not_used_when_no_live_file_exists(tmp_path: Path) -> None:
    """A scenario that exists only as a draft must not be silently adopted."""
    adapter = _adapter(tmp_path)
    _write(adapter.scenarios_dir / "_drafts" / "ghost.json", {"id": "ghost"})

    resolved = adapter._scenario_path_for("ghost")

    assert resolved.name == "ghost.json"
    assert "_drafts" not in resolved.parts, (
        "resolving a draft-only id would make a retired scenario look available"
    )
