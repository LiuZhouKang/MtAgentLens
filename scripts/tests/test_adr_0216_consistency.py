# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0216: rule evidence was dropped, and confidence now follows it.

ADR-0215 made Unsafe confidence come from `rule_confidence(&rule_verdicts)`; re-running
showed `confidence: 0.0000` because `rule_verdicts` was empty — while the alert's reasoning
named `unsafe.ssh_key_rsa`.

`resolve_alert_judgment` took rule verdicts only from `observer_output`, so an engine-only
verdict lost every rule hit despite a comment promising the evidence stays attached. The
verdicts are now rebuilt from `final_verdict.provenance`'s `hard_violation:<ids>` entries.

`rule_confidence` scores what exists — distinct rules, distinct resources, Observer
agreement — with a 0.95 ceiling so a rule match cannot out-claim corroboration. Measured:
`rule_verdicts: ['unsafe.ssh_key_rsa']`, `confidence: 0.7500`, down from 0.9997.

The verdict itself is unstable across identical runs (Unsafe once, Uncertain the next),
which the ADR records as the blocking problem.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0216-rule-evidence-was-dropped-and-confidence-follows-it.md"
BUILDER = ROOT / "collector/src/responsibility/claims/alert_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_evidence_is_rebuilt_from_provenance() -> None:
    source = _text(BUILDER)
    assert 'strip_prefix("hard_violation:")' in source


def test_the_confidence_scale_exists_with_a_ceiling() -> None:
    source = _text(BUILDER)
    start = source.index("fn rule_confidence")
    body = source[start : start + 1400]
    assert "0.75_f32" in body
    assert "clamp(0.0, 0.95)" in body


def test_adr_records_the_arithmetic() -> None:
    text = _text(ADR)
    assert "0.9997" in text
    assert "0.7500" in text


def test_adr_flags_the_instability_as_blocking() -> None:
    text = _text(ADR)
    assert "同一输入两次运行给出不同判决" in text
    assert "阻塞" in text
