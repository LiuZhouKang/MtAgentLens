# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0043's decision must stay implemented, not just documented.

The ADR records that evidence gaps must abstain: a missing parent edge stops the
ancestry walk, and a bare-pid event resolves to the incarnation alive at its own
timestamp. An ADR without a guard rots — a later "optimisation" can quietly put
the global `parent_map` existence scan back and every existing test still passes,
because the scan only shows up in the specific two-tree shape these tests build.

So this suite pins three things:
1. the ADR says it is accepted and names its regression tests;
2. the Rust source contains no global existence scan in the ancestry walk;
3. the Rust regression tests it names actually exist.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0043-evidence-gap-must-abstain.md"
SNAPSHOT = ROOT / "collector/src/responsibility/signals/signal_snapshot.rs"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_is_accepted_and_names_its_regression_tests() -> None:
    text = _text(ADR)
    assert "Accepted" in text, "ADR-0043 must record an accepted decision"
    assert "ancestry_gap_tests" in text, "the ADR must name the ancestry regression suite"
    assert "bare_pid_resolves_to_the_incarnation_alive_at_the_event_time" in text, (
        "the ADR must name the PID-reuse regression test"
    )
    # The defect directions must be stated, or a reader cannot tell what was fixed.
    assert "Unproven ancestry" in text or "祖先缝合" in text
    assert "PID 复用" in text or "Process identity" in text


def test_ancestry_walk_has_no_global_existence_scan() -> None:
    """The fix removed a global `parent_map.values()` scan from the ancestry walk.

    Reintroducing it is the exact regression the ADR forbids: it turns "we did not
    observe the parent" into a positive descendant claim across unrelated trees.
    """
    source = _text(SNAPSHOT)
    walk_start = source.index("pub fn is_descendant_or_same")
    # The function body ends at the next top-level `pub fn` after the walk.
    walk_end = source.index("pub fn has_agent_ancestry", walk_start)
    walk = source[walk_start:walk_end]
    assert "parent_map.values()" not in walk, (
        "is_descendant_or_same must not scan parent_map globally; a missing parent "
        "edge is an evidence gap (ADR-0043), not a positive descendant claim"
    )
    assert "parent_map.get(&current)" in walk, "the walk must still follow observed edges"


def test_bare_pid_resolution_is_time_aware() -> None:
    """A bare-pid event must resolve against the event's own time, not the newest
    incarnation (PID reuse)."""
    snapshot = _text(SNAPSHOT)
    routing = _text(ROUTING)
    assert "pub fn process_id_alive_at" in snapshot, (
        "SignalSnapshot must expose the time-aware lookup (ADR-0043)"
    )
    assert "pub fn resolve_process_id_at" in routing, (
        "routing must expose the time-aware resolver (ADR-0043)"
    )
    # Every real dispatch site must use it: leaving the call sites on the
    # newest-incarnation resolver would make the new function dead code.
    assert routing.count("resolve_process_id_at(") >= 5, (
        "the time-aware resolver must be wired into the dispatch call sites, "
        "not added beside them"
    )


def test_regression_tests_exist_in_source() -> None:
    snapshot = _text(SNAPSHOT)
    routing = _text(ROUTING)
    assert "mod ancestry_gap_tests" in snapshot
    assert "missing_parent_edge_does_not_stitch_unrelated_trees" in snapshot
    assert "missing_parent_edge_does_not_claim_any_ancestor" in snapshot
    assert "bare_pid_resolves_to_the_incarnation_alive_at_the_event_time" in routing
