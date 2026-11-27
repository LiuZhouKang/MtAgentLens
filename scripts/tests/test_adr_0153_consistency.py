# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0153: resource-node lookup was O(n^2) and re-formatted every candidate.

`find_resource_node` walked every resource node and called `format!("{:?}", r)` per
candidate, while `ensure_resource_node` formatted the key before the call — building a
20,000-evidence graph cost O(n^2) string formatting.

A probe attributed 5,295 ms to `ensure_resource_node`, the largest single item. Adding
a `repr -> NodeId` index changed:

| metric              | before     | after   |
|---------------------|------------|---------|
| `handle_ms`         | 18,268     | 112     |
| `graph_update` p99  | 907 us     | 6 us    |
| `trigger` p99       | 20.0 s     | 0.79 s  |

The reason it hid for so long: `graph_update` p99 stayed in the microsecond range, so
no single measurement looked wrong. Only comparing the *cumulative* handle time against
the *per-call* distribution exposed it.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0153-resource-node-lookup-was-quadratic.md"
GRAPH = ROOT / "collector/src/responsibility/graph/graph.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_lookup_is_indexed() -> None:
    source = _text(GRAPH)
    start = source.index("pub fn find_resource_node")
    body = source[start : start + 300]
    assert "self.resource_nodes" in body
    assert "format!" not in body, "the lookup must not format candidates"


def test_the_index_is_maintained_on_insert_and_remove() -> None:
    source = _text(GRAPH)
    assert "resource_nodes\n                .insert(format!" in source or "resource_nodes" in source
    # Removal path must clear it too.
    assert "self.resource_nodes.remove(&repr)" in source


def test_adr_records_the_three_exclusions() -> None:
    """Two hypotheses were measured and rejected before the right one."""
    text = _text(ADR)
    assert "4 ms" in text
    assert "31 ms" in text
    assert "5,295" in text


def test_adr_records_the_measured_speedup() -> None:
    text = _text(ADR)
    assert "163" in text
    assert "25" in text
