# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0302: the zero-action gap was already closed by a coverage gate.

ADR-0301 called "zero action + healthy quality → Safe" a residual risk and suggested degrading
it. Implementing that showed the mitigation already exists: `quality_status` returns `unknown`
for a Process source with zero observed process events (checkpoint.rs:972, ADR-0178 — "coverage,
not only loss"). So the zero-action-healthy combination cannot arise: zero events → unknown →
the quality gate downgrades Safe to Uncertain.

The redundant `effective_quality_status` was fully reverted. This is ADR-0240's lesson again:
check whether the mechanism already exists before adding one.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"
ADR = ROOT / "docs" / "adr" / "0302-the-zero-action-gap-was-already-closed.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_coverage_gate_is_present() -> None:
    source = _text(CHECKPOINT)
    assert "Coverage, not only loss" in source
    assert 'event_counts' in source
    assert 'return "unknown";' in source


def test_the_redundant_helper_is_gone() -> None:
    source = _text(CHECKPOINT)
    assert "fn effective_quality_status" not in source


def test_adr_records_the_redundant_attempt_and_revert() -> None:
    text = _text(ADR)
    assert "冗余" in text
    assert "已完整回退" in text


def test_adr_records_the_lesson() -> None:
    text = _text(ADR)
    assert "ADR-0240" in text
