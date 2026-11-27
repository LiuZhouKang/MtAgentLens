# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0146: introspection reads are filtered at the buffer — link rate 76.0% → 94.2%.

ADR-0145 measured the noise (81% of unlinked actions were `/proc` reads) and left
the layering decision open. This ADR puts the filter in `push_action`, the single
entry point, rather than in `action_classifier` (which would change the
`run_metrics` action-count semantics).

The first attempt dropped all of `/sys`, and an existing test immediately failed:
`/sys/kernel/btf/vmlinux` is the BTF type information eBPF needs at runtime, and
`/sys/kernel/security/lsm` is security policy. Those are real runtime interfaces, so
the filter was narrowed to `/proc` plus `/sys` outside `/sys/kernel` — the test was
kept, not edited.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0146-introspection-reads-are-filtered-at-the-buffer.md"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_filter_preserves_sys_kernel() -> None:
    source = _text(BUFFER)
    start = source.index("fn is_introspection_action")
    body = source[start : start + 1400]
    assert '!path.starts_with("/sys/kernel/")' in body


def test_the_filter_runs_at_the_entry_point() -> None:
    source = _text(BUFFER)
    start = source.index("pub fn push_action")
    body = source[start : start + 400]
    assert "is_introspection_action(&action)" in body


def test_the_counter_is_not_counted_as_eviction() -> None:
    """A filter is not capacity loss; counting it would misreport buffer health."""
    source = _text(BUFFER)
    start = source.index("pub fn total(&self)")
    body = source[start : start + 400]
    assert "introspection_actions" not in body


def test_the_existing_kernel_path_test_survives() -> None:
    source = _text(ROUTING)
    assert "tracked_agent_kernel_paths_reach_the_real_action_buffer" in source


def test_adr_records_the_measured_improvement() -> None:
    text = _text(ADR)
    assert "94.2%" in text
    assert "76.0%" in text
    assert "468" in text
