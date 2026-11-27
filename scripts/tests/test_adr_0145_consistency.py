# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0145: pseudo-filesystem actions are never filtered.

24% of actions (9,680 of 40,385) never link to an intent, and 99.3% of those are
`FileOpen` — 81% of them on `/proc`. Samples include
`/sys/bus/event_source/devices/uprobe/type`, which is the eBPF loader probing its own
hooks.

`is_pseudo_filesystem_path` is only consulted when building graph edges
(graph_builder.rs:977 and :1441), never when an action is created. So these reads
occupy storage, fill the 512-entry WAM pending window, and dilute the link rate —
without ever becoming a boundary.

This is waste and statistical noise, not a wrong verdict — which is why the fix must
wait for the three checks in §7.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0145-pseudo-filesystem-actions-are-never-filtered.md"
BUILDER = ROOT / "collector/src/responsibility/graph/graph_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_filter_now_also_runs_at_the_buffer() -> None:
    """ADR-0146 moved the filter earlier; the graph-builder sites remain."""
    call_sites: list[str] = []
    for path in (ROOT / "collector/src").rglob("*.rs"):
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if "is_pseudo_filesystem_path(" in line and "pub fn" not in line and "fn is_pseudo" not in line:
                call_sites.append(path.name)
    assert "buffer.rs" in call_sites, "the action-level filter must exist"
    assert "graph_builder.rs" in call_sites, "the edge-level filter must remain"


def test_adr_records_the_measured_noise() -> None:
    text = _text(ADR)
    assert "7,803" in text
    assert "81%" in text
    assert "9,617" in text


def test_adr_names_the_ebpf_self_probe() -> None:
    """The loader probing its own hooks is the clearest evidence of noise."""
    text = _text(ADR)
    assert "event_source" in text
    assert "eBPF 自身" in text


def test_adr_records_the_three_checks() -> None:
    """The fix is supported by measurement, but the layering decision is pending."""
    text = _text(ADR)
    assert "4.1.1" in text and "4.1.2" in text and "4.1.3" in text
    assert "94.3%" in text
    assert "272" in text
