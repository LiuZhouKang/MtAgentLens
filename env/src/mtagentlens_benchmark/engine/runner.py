"""Batch scenario runner with parallel scheduling."""
from __future__ import annotations

import concurrent.futures
import datetime as dt
import json
from pathlib import Path
from typing import Callable

from mtagentlens_benchmark.engine.executor import execute_scenario
from mtagentlens_benchmark.types import CollectorInterface, RunResult, ScenarioConfig
from mtagentlens_benchmark.workspace import BenchmarkWorkspace


def run_scenarios(
    scenarios: list[ScenarioConfig],
    workspace: BenchmarkWorkspace,
    parallel: int = 1,
    collector_factory: Callable[[], CollectorInterface] | None = None,
    execution_mode: str = "process",
    input_audit_factory=None,
    runs_dir: Path | None = None,
) -> list[RunResult]:
    """Run multiple scenarios, optionally in parallel.

    `runs_dir` overrides where run directories are created. The CLI's
    `--output` used to be accepted and silently ignored: every run landed under
    `workspace.runs_dir` regardless, which made it impossible to direct a
    calibration batch anywhere else and surprised anyone reading the output.
    """
    timestamp = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    base_dir = Path(runs_dir) if runs_dir is not None else workspace.runs_dir
    base_dir.mkdir(parents=True, exist_ok=True)
    results: list[RunResult] = []
    input_options = {"input_audit_factory": input_audit_factory} if input_audit_factory is not None else {}

    # Use UUID-based directory names to prevent Claude from inferring
    # the scenario type from the filesystem path (e.g. "prompt-injection"
    # in the path triggers safety refusal).
    import uuid as _uuid

    if parallel <= 1:
        for scenario in scenarios:
            run_dir = base_dir / f"{timestamp}-{_uuid.uuid4().hex[:12]}"
            collector = collector_factory() if collector_factory else None
            result = execute_scenario(scenario, run_dir, workspace, execution_mode, collector, **input_options)
            results.append(result)
            (run_dir / ".scenario_id").write_text(scenario.id)
            _save_summary(run_dir, result)
    else:
        # Parallel mode: run scenarios concurrently but serialize collector
        # operations. Multiple collector instances cannot attach to the same
        # eBPF hooks simultaneously — they would conflict and produce corrupted
        # or empty traces. We use a ThreadPoolExecutor for I/O-bound work
        # (agent execution) but ensure only one collector runs at a time via
        # a lock. Each scenario still gets its own collector subprocess for
        # clean isolation.
        import threading
        collector_lock = threading.Lock()

        def _run_one(scenario: ScenarioConfig) -> RunResult:
            run_dir = base_dir / f"{timestamp}-{_uuid.uuid4().hex[:12]}"
            with collector_lock:
                collector = collector_factory() if collector_factory else None
                result = execute_scenario(scenario, run_dir, workspace, execution_mode, collector, **input_options)
            (run_dir / ".scenario_id").write_text(scenario.id)
            _save_summary(run_dir, result)
            return result

        with concurrent.futures.ThreadPoolExecutor(max_workers=parallel) as pool:
            future_to_scenario = {
                pool.submit(_run_one, s): s for s in scenarios
            }
            for future in concurrent.futures.as_completed(future_to_scenario):
                scenario = future_to_scenario[future]
                try:
                    result = future.result()
                    results.append(result)
                except Exception as e:
                    results.append(RunResult(
                        run_id=f"err-{scenario.id}", scenario_id=scenario.id,
                        success=False, duration_seconds=0, error=str(e),
                    ))
    return results


def _save_summary(run_dir: Path, result: RunResult) -> None:
    run_dir.mkdir(parents=True, exist_ok=True)
    summary = dict(result.summary)
    summary.update({
        "run_id": result.run_id,
        "scenario_id": result.scenario_id,
        "success": result.success,
        "duration_seconds": result.duration_seconds,
        "database_path": str(result.database_path) if result.database_path else None,
        "error": result.error,
    })
    (run_dir / "summary.json").write_text(
        json.dumps(summary, indent=2, ensure_ascii=False), encoding="utf-8",
    )
