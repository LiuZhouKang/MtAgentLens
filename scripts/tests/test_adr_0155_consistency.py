# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0155: the remaining ~330 ms of trigger cost is still unattributed.

Four hypotheses were measured and rejected this round:

| hypothesis                        | measurement                     |
|-----------------------------------|---------------------------------|
| probe `Instant::now()` overhead   | probes removed, still 362 ms    |
| `push_node`/`push_edge` clone     | changed to move, still 332 ms   |
| `find_*_by_id().cloned()`         | 17 ms                           |
| `graph_builder.handle`            | `total_ns` = 130 ms             |

`[TRG-LOOP] n=30499 loop_ms=471 lookup_ms=17 handle_ms=121 other_ms=332` — `other`
is 70% of the loop at 10.8 us/item, slower than `handle` itself.

`perf record` captured only 700 samples, all in `ringbuf_map_poll_kern`, because no
agent scenario was running concurrently so no trigger ever fired.

The move-instead-of-clone change is kept (it removes real allocation) but the measured
time did not move. The remaining cost is honestly unattributed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0155-the-remaining-trigger-cost-is-still-unattributed.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_items_are_moved_not_cloned() -> None:
    source = _text(RUNTIME)
    assert "for node in delta.new_nodes {" in source.replace("                    ", "")
    # The delta path must not clone; other paths (pbc_delta) may still.
    delta_block = source[source.index("(ADR-0155)") : source.index("(ADR-0155)") + 400]
    assert "push_node(node)" in delta_block
    assert "push_edge(edge)" in delta_block
    assert ".clone()" not in delta_block


def test_adr_records_the_four_exclusions() -> None:
    text = _text(ADR)
    assert "362" in text
    assert "332" in text
    assert "17 ms" in text
    assert "130 ms" in text


def test_adr_records_the_perf_failure() -> None:
    text = _text(ADR)
    assert "ringbuf_map_poll_kern" in text
    assert "700" in text


def test_adr_states_the_cost_is_unattributed() -> None:
    text = _text(ADR)
    assert "未归因" in text
