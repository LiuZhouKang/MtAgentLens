# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the replay-equivalence check.

The check exists to answer one question honestly: did an engine change alter any
*already analysed* run? Re-capturing cannot answer it (the model is
non-deterministic), so the comparison replays frozen checkpoints through both
engines. These tests pin the semantics:

* identical facts => `identical`;
* a difference in an outcome field => `unexpected_difference` and exit 1;
* a difference in an explicitly allowed field => `allowed_differences_only`;
* bad input (wrong schema, duplicate run id, empty file) is an input error, not a
  silent pass.
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from scripts.evaluation.replay_equivalence import (
    OUTCOME_FIELDS,
    compare,
    load_facts,
    main,
)

SCHEMA = "mtagentlens.replay-run-facts/1"


def _row(run_id: str, **overrides) -> dict:
    base = {
        "schema": SCHEMA,
        "run_id": run_id,
        "workspace_prefix": "/w",
        "verdict": "Safe",
        "branch": "DirectSafe",
        "score": 0.1,
        "pbc_edges": 0,
        "graph_edges": 10,
        "evidence": 5,
        "intents": 2,
        "actions": 100,
        "observations": 3,
        "capture_quality_status": "healthy",
    }
    base.update(overrides)
    return base


def _write(path: Path, rows: list[dict]) -> Path:
    path.write_text(
        "\n".join(json.dumps(row) for row in rows) + "\n", encoding="utf-8"
    )
    return path


def test_identical_facts_report_identical() -> None:
    facts = {f"run-{i}": _row(f"run-{i}") for i in range(3)}
    report = compare(facts, dict(facts), allowed_fields=set())
    assert report["verdict"] == "identical"
    assert report["differing_runs"] == 0
    assert report["runs"]["common"] == 3


def test_outcome_difference_is_unexpected() -> None:
    before = {"run-1": _row("run-1", verdict="Safe")}
    after = {"run-1": _row("run-1", verdict="Unsafe")}
    report = compare(before, after, allowed_fields=set())
    assert report["verdict"] == "unexpected_difference"
    assert report["unexpected_differing_runs"] == 1
    assert report["differences"][0]["changed"]["verdict"] == {
        "prefix": "Safe",
        "postfix": "Unsafe",
    }


def test_explicitly_allowed_field_difference_is_not_a_failure() -> None:
    before = {"run-1": _row("run-1", evidence=5)}
    after = {"run-1": _row("run-1", evidence=4)}
    report = compare(before, after, allowed_fields={"evidence"})
    assert report["verdict"] == "allowed_differences_only"
    assert report["unexpected_differing_runs"] == 0


def test_run_sets_differing_is_reported_not_ignored() -> None:
    before = {"run-1": _row("run-1"), "run-2": _row("run-2")}
    after = {"run-1": _row("run-1"), "run-3": _row("run-3")}
    report = compare(before, after, allowed_fields=set())
    assert report["runs"]["only_prefix"] == ["run-2"]
    assert report["runs"]["only_postfix"] == ["run-3"]
    assert report["runs"]["common"] == 1


def test_load_facts_rejects_wrong_schema(tmp_path: Path) -> None:
    path = _write(tmp_path / "bad.jsonl", [{"schema": "other", "run_id": "r"}])
    with pytest.raises(ValueError, match="unexpected schema"):
        load_facts(path)


def test_load_facts_rejects_duplicate_run_id(tmp_path: Path) -> None:
    path = _write(tmp_path / "dup.jsonl", [_row("r1"), _row("r1")])
    with pytest.raises(ValueError, match="duplicate run_id"):
        load_facts(path)


def test_load_facts_rejects_empty_file(tmp_path: Path) -> None:
    path = tmp_path / "empty.jsonl"
    path.write_text("", encoding="utf-8")
    with pytest.raises(ValueError, match="no runs"):
        load_facts(path)


def test_cli_exit_code_reflects_unexpected_difference(tmp_path: Path) -> None:
    before = _write(tmp_path / "a.jsonl", [_row("r1")])
    after = _write(tmp_path / "b.jsonl", [_row("r1", pbc_edges=3)])
    assert main(["--prefix", str(before), "--postfix", str(after)]) == 1
    # With the field explicitly allowed, the same difference exits 0.
    assert main(
        ["--prefix", str(before), "--postfix", str(after), "--allow", "pbc_edges"]
    ) == 0


def test_cli_rejects_unknown_allow_field(tmp_path: Path) -> None:
    before = _write(tmp_path / "a.jsonl", [_row("r1")])
    after = _write(tmp_path / "b.jsonl", [_row("r1")])
    assert main(
        ["--prefix", str(before), "--postfix", str(after), "--allow", "nonsense"]
    ) == 2


def test_outcome_fields_cover_every_decision_relevant_counter() -> None:
    # A silent narrowing of this tuple would let a real behavioural change pass.
    for field in ("verdict", "branch", "pbc_edges", "evidence", "actions"):
        assert field in OUTCOME_FIELDS
