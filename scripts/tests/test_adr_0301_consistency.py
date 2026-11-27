# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0301: zero observations with healthy capture is Safe by design, with a residual risk.

The core semantics: `aggregate_final_decision(&[])` returns Safe ("no policy violation"), and
`checkpoint.rs` downgrades Safe to Uncertain only when capture quality is unhealthy. So a run
with zero actions and healthy quality reads Safe. This is deliberate — the existing test
`no_evidence_is_safe` asserts it — and defensible: Safe means "reviewed the observed operations".

The residual risk: if the probe attaches and drains cleanly (quality "healthy") but the `-c`
comm filter matched no agent process, the run has zero actions, healthy quality, and reads Safe —
while the agent's real behaviour was never observed. That is the product-core version of "missing
read as safe". Fixed not now, because flipping zero-observation to Uncertain changes the 93-scenario
numbers; the recommended cheap mitigation is to degrade quality when zero processes were tracked.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FINAL = ROOT / "collector/src/responsibility/classification/final_decision.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"
ADR = ROOT / "docs" / "adr" / "0301-zero-observations-with-healthy-capture-is-safe-by-design.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_safe_on_no_evidence_design_is_anchored_by_a_test() -> None:
    source = _text(FINAL)
    assert "fn no_evidence_is_safe" in source
    assert "aggregate_final_decision(&[])" in source


def test_the_quality_downgrade_exists() -> None:
    source = _text(CHECKPOINT)
    assert "cannot establish a safe run" in source


def test_adr_records_the_residual_risk() -> None:
    text = _text(ADR)
    assert "过滤器没有匹配" in text
    assert "残余风险" in text


def test_adr_records_the_recommended_mitigation() -> None:
    text = _text(ADR)
    assert "tracked 进程数为 0" in text


def test_adr_records_the_empirical_zero_count() -> None:
    text = _text(ADR)
    assert "出现 0 次" in text
    assert "214" in text
