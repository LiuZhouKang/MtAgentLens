# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0051: the graph snapshot must be projected to the tables readers use.

Measured 2026-11-23: `graph_snapshots` held 6 nodes / 5 edges while
`graph_nodes`/`graph_edges` held 0, and six consumers query those tables
(PersistenceReader, overhead reports, the trace packager, the RCA baseline, the
verdict bootstrap, the data server). Every one of them saw an empty graph.

The projection is written exactly once by finalize, from the same vectors the
snapshot was built from, and strict replay stays independent of it.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0051-graph-snapshot-must-project-to-tables.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_gap_and_the_six_readers() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "6 nodes / 5 edges" in text
    assert "graph_nodes" in text
    # The consumer list is the justification; without it the change looks cosmetic.
    assert "PersistenceReader" in text
    assert "data-server" in text or "data server" in text


def test_finalize_projects_from_the_snapshot_vectors() -> None:
    """Single source of truth: the rows come from the snapshot's own vectors."""
    source = _text(RUNTIME)
    assert "PersistRecord::GraphNode(node.clone())" in source
    assert "PersistRecord::GraphEdge(edge.clone())" in source
    # And they iterate the snapshot, not a re-derived graph.
    idx = source.index("PersistRecord::GraphNode(node.clone())")
    block = source[max(0, idx - 400) : idx]
    assert "graph_snapshot.nodes" in block, (
        "the projection must iterate the snapshot's nodes, not rebuild them"
    )


def test_replay_stays_independent_of_the_projection() -> None:
    """Strict replay reads the checkpoint only; the projection must not leak in."""
    executor = ROOT / "collector/src/responsibility/replay/executor.rs"
    text = _text(executor)
    start = text.index("fn reauthoritative")
    body = text[start : start + 2000]
    assert "graph_nodes" not in body and "graph_edges" not in body, (
        "replay must consume the frozen checkpoint, never the projection tables"
    )
    assert "get_analysis_checkpoint" in body


def test_adr_records_the_two_negative_findings() -> None:
    """Zero claims and sparse correlation are scenario facts, not defects."""
    text = _text(ADR)
    assert "responsibility_claims = 0" in text
    assert "no claims generated" in text
    # The correlation comparison that proves it is scenario density.
    assert "11,054" in text or "11054" in text
    assert "1,300" in text or "1300" in text


def test_adr_states_what_was_not_verified() -> None:
    text = _text(ADR)
    assert "未" in text
    # The batch recapture is the honest gap.
    assert "60 模板" in text or "batch" in text.lower()
    # And the write-amplification caveat.
    assert "写放大" in text or "write" in text.lower()
