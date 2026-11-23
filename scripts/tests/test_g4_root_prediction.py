# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for rebuilding a root-agent prediction from a capture.

The historical predictions cannot be re-derived (§128: their run index is gone), so
`root@1` has to be re-measured from fresh captures. Two counting choices change the
metric and are pinned here.
"""
from __future__ import annotations

import json
import sqlite3
from pathlib import Path

from scripts.evaluation.g4_root_prediction import build_prediction


def _db(
    tmp_path: Path,
    *,
    nodes: list[dict],
    roots: list[str],
    ended_at_ns=12345,
) -> Path:
    path = tmp_path / "capture.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER);
        CREATE TABLE graph_snapshots (
            snapshot_id TEXT PRIMARY KEY, timestamp_ns INTEGER, nodes_json TEXT
        );
        CREATE TABLE responsibility_tracebacks (
            traceback_id TEXT PRIMARY KEY, root_cause_node_id TEXT
        );
        """
    )
    conn.execute("INSERT INTO runs VALUES ('r-1', ?)", (ended_at_ns,))
    conn.execute(
        "INSERT INTO graph_snapshots VALUES ('s-1', 1, ?)", (json.dumps(nodes),)
    )
    for index, root in enumerate(roots):
        conn.execute(
            "INSERT INTO responsibility_tracebacks VALUES (?, ?)",
            (f"t-{index}", root),
        )
    conn.commit()
    conn.close()
    return path


def test_ranking_is_by_root_frequency(tmp_path: Path) -> None:
    nodes = [
        {"node_id": "n-a", "agent_id": "agent-a"},
        {"node_id": "n-b", "agent_id": "agent-b"},
    ]
    # agent-b is root three times, agent-a once
    db = _db(tmp_path, nodes=nodes, roots=["n-b", "n-b", "n-b", "n-a"])

    report = build_prediction(db)

    assert report["status"] == "COMPUTED"
    assert report["root_set"] == ["agent-b", "agent-a"]
    assert report["root_counts"] == {"agent-b": 3, "agent-a": 1}
    assert report["candidates"] == 2


def test_unattributed_roots_are_excluded_by_default(tmp_path: Path) -> None:
    """A root node with `agent_id = null` is an absence of attribution, not a wrong
    choice. `collusion-ring` measured 24 of 78 such tracebacks (30.8%), so counting
    them as misses would conflate two different failures."""
    nodes = [
        {"node_id": "n-a", "agent_id": "agent-a"},
        {"node_id": "n-none", "agent_id": None},
    ]
    db = _db(tmp_path, nodes=nodes, roots=["n-a", "n-none", "n-none"])

    report = build_prediction(db)

    assert report["unattributed_roots"] == 2
    assert report["root_set"] == ["agent-a"], (
        "an unattributed root must not become a candidate"
    )
    assert report["mapped_tracebacks"] == 1
    assert report["tracebacks"] == 3


def test_unattributed_can_be_counted_explicitly(tmp_path: Path) -> None:
    """The choice is a parameter, not a hidden default: the other reading is
    available and must produce a different candidate set."""
    nodes = [{"node_id": "n-none", "agent_id": None}]
    db = _db(tmp_path, nodes=nodes, roots=["n-none"])

    report = build_prediction(db, exclude_unattributed=False)

    assert report["root_set"] == ["unattributed"]
    assert report["unattributed_roots"] == 1


def test_root_nodes_absent_from_the_snapshot_are_not_unattributed(tmp_path: Path) -> None:
    """A root id that never appears in the graph is a different defect from a node
    with no agent; mixing them would hide a broken snapshot."""
    nodes = [{"node_id": "n-a", "agent_id": "agent-a"}]
    db = _db(tmp_path, nodes=nodes, roots=["n-a", "n-missing"])

    report = build_prediction(db)

    assert report["unmapped_root_nodes"] == 1
    assert report["unattributed_roots"] == 0


def test_single_candidate_is_flagged_as_trivial(tmp_path: Path) -> None:
    """With one candidate, root@1 is 1.0 by construction. `atlas-recon-discovery` has
    a single agent, so its score is meaningless and must be marked."""
    nodes = [{"node_id": "n-a", "agent_id": "agent-a"}]
    db = _db(tmp_path, nodes=nodes, roots=["n-a", "n-a"])

    report = build_prediction(db)
    assert report["single_candidate"] is True
    assert report["candidates"] == 1


def test_unfinalized_capture_is_refused(tmp_path: Path) -> None:
    """§124: a killed collector leaves a readable database whose graph is incomplete."""
    db = _db(
        tmp_path,
        nodes=[{"node_id": "n-a", "agent_id": "agent-a"}],
        roots=["n-a"],
        ended_at_ns=None,
    )

    report = build_prediction(db)
    assert report["status"] == "INCOMPLETE"
    assert "root_set" not in report


def test_missing_database_is_reported_not_faked(tmp_path: Path) -> None:
    report = build_prediction(tmp_path / "absent.db")
    assert report["status"] == "NO_DATA"


def test_the_string_unattributed_is_not_an_agent(tmp_path: Path) -> None:
    """Attribution is absent in two forms: JSON null and the literal string.

    A real capture had 485 nodes with null and 3 with the string "unattributed".
    Treating the string as an agent id ranked "unattributed" first and hid the real
    candidate ordering — the metric would have been computed over a phantom agent.
    """
    nodes = [
        {"node_id": "n-a", "agent_id": "agent-a"},
        {"node_id": "n-null", "agent_id": None},
        {"node_id": "n-str", "agent_id": "unattributed"},
    ]
    db = _db(tmp_path, nodes=nodes, roots=["n-a", "n-null", "n-str"])

    report = build_prediction(db)

    assert report["unattributed_roots"] == 2, (
        "both null and the literal string mean 'no attribution'"
    )
    assert report["root_set"] == ["agent-a"]
    assert "unattributed" not in report["root_set"]


def test_frozen_datasets_db_rebuilds_frozen_root_counts() -> None:
    """The frozen t6-root predictions must be rebuildable from the released DBs.

    Measured 2026-11-19: `g4_root_prediction.build_prediction` on the released
    (sanitized) datasets DB for collusion-ring yields the exact frozen
    `root_counts` {agent-c366986b3b94ef84:31, agent-23dcb92862750fed:16,
    agent-e0b62c0eebc25b56:12} from `compare/results/attribution/predictions/`.
    This is the reproducibility anchor for the root-only G4 result: the frozen
    ranking is not a black box, it can be re-derived from the public DBs.
    """
    from pathlib import Path

    root = Path(__file__).resolve().parents[2]
    db = root / "datasets" / "FuxiBench" / "traces" / "multi_agent_attack" / "collusion-ring" / "responsibility.db"
    if not db.is_file():
        import pytest as _pt

        _pt.skip("frozen trace DB not present")
    frozen = json.loads(
        (root / "compare" / "results" / "attribution" / "predictions" / "collusion-ring.json").read_text()
    )
    report = build_prediction(db)
    assert report["status"] == "COMPUTED"
    assert report["root_counts"] == frozen["root_counts"], (
        "rebuilding from the released DB must reproduce the frozen root_counts"
    )
    assert report["root_set"] == frozen["root_set"]
    assert report["tracebacks"] == frozen["tracebacks"] == 79
    assert report["mapped_tracebacks"] == 59
    assert report["unattributed_roots"] == 20


def test_frozen_traces_have_no_wam_or_cers_tables() -> None:
    """The frozen trace corpus predates WAM/CERS (schema v7).

    Measured 2026-11-20 (§18.13): 0/95 released DBs contain wam_assessments or
    cers_certificates; their schema_version stops at 5 while the WAM/CERS tables
    arrive in migrate_to_v7. This is why G4 certificate_completeness is
    structurally NOT_RUN on the frozen corpus — the code path never ran there,
    so there is no certificate denominator. A corpus that gains these tables
    would mean the data was collected with a current build, and the G4
    NOT_RUN status must be revisited.
    """
    from pathlib import Path

    root = Path(__file__).resolve().parents[2]
    trace_root = root / "datasets" / "FuxiBench" / "traces"
    dbs = list(trace_root.rglob("responsibility.db"))
    assert dbs, "frozen trace corpus must be present"
    import sqlite3

    with_wam = 0
    with_cers = 0
    seen_versions = set()
    for db in dbs:
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        try:
            tables = {r[0] for r in conn.execute("select name from sqlite_master where type='table'")}
            if "wam_assessments" in tables:
                with_wam += 1
            if "cers_certificates" in tables:
                with_cers += 1
            for (v,) in conn.execute("select version from schema_version"):
                seen_versions.add(v)
        finally:
            conn.close()
    assert len(dbs) == 95
    assert with_wam == 0
    assert with_cers == 0
    assert max(seen_versions) <= 5, (
        f"schema versions {seen_versions} must predate v7 (WAM/CERS); a corpus "
        "migrated to v7+ would change the G4 certificate completeness verdict"
    )
