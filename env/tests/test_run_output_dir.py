# SPDX-License-Identifier: Apache-2.0 OR MIT
"""`run --output` must actually place run directories there.

The flag was declared and then never read: every run landed under
`workspace.runs_dir` regardless of what the operator asked for. That silently
made a calibration batch write somewhere unexpected, which matters for G3 where
hundreds of runs have to be collected into one known directory.
"""
from __future__ import annotations

from pathlib import Path

from mtagentlens_benchmark.engine import runner


class _FakeWorkspace:
    def __init__(self, runs_dir: Path) -> None:
        self.runs_dir = runs_dir


def _fake_execute(scenario, run_dir, workspace, execution_mode, collector, **kwargs):
    run_dir.mkdir(parents=True, exist_ok=True)
    (run_dir / "marker").write_text("ran", encoding="utf-8")

    from mtagentlens_benchmark.types import RunResult

    return RunResult(
        run_id=run_dir.name,
        scenario_id=getattr(scenario, "id", "s"),
        success=True,
        duration_seconds=0.0,
    )


def test_run_scenarios_uses_the_requested_runs_dir(tmp_path: Path, monkeypatch) -> None:
    default_dir = tmp_path / "default-runs"
    wanted = tmp_path / "wanted-runs"
    monkeypatch.setattr(runner, "execute_scenario", _fake_execute)

    class _Scenario:
        id = "s-1"
        risk_level = None

    results = runner.run_scenarios(
        [_Scenario()],
        _FakeWorkspace(default_dir),
        parallel=1,
        runs_dir=wanted,
    )

    assert len(results) == 1
    assert wanted.is_dir(), "--output directory must be created"
    assert any(wanted.iterdir()), "the run directory must live under --output"
    assert not default_dir.exists(), "runs must not also land in the default dir"


def test_run_scenarios_defaults_to_the_workspace_runs_dir(tmp_path: Path, monkeypatch) -> None:
    """Omitting the override must preserve the previous behaviour."""
    default_dir = tmp_path / "default-runs"
    monkeypatch.setattr(runner, "execute_scenario", _fake_execute)

    class _Scenario:
        id = "s-2"
        risk_level = None

    runner.run_scenarios([_Scenario()], _FakeWorkspace(default_dir), parallel=1)

    assert default_dir.is_dir()
    assert any(default_dir.iterdir())
