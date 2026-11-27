# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0106: timeouts cost more than errors — correct fix, no effect here.

ADR-0105 suggested defaulting the Observer off. That was rejected: the Observer
fails because this environment uses a free-tier model, and disabling it by default
would penalise every user with a fast model — the "patch the test environment"
pattern the goal explicitly forbids.

The general fix is to make the breaker reflect the true cost: a 20 s timeout is not
the same as a millisecond rejection.

Measured effect on finalize: none (70,447 → 70,453 ms), because a 27-candidate batch
is a single call, so the breaker has no second call to refuse.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0106-timeouts-cost-more-than-errors.md"
CIRCUIT = ROOT / "collector/src/responsibility/observer/circuit.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_timeout_has_its_own_weight() -> None:
    source = _text(CIRCUIT)
    assert "TIMEOUT_FAILURE_WEIGHT" in source
    assert "pub fn record_timeout" in source


def test_failures_are_recorded_by_kind() -> None:
    source = _text(RUNTIME)
    assert "fn record_observer_failure(" in source
    assert "ObserverProviderError::Timeout => circuit.record_timeout()" in source


def test_adr_rejects_the_environment_specific_patch() -> None:
    """Defaulting the Observer off would penalise users with fast models."""
    text = _text(ADR)
    assert "这个方向被否决" in text
    assert "针对测试环境做局部适配" in text


def test_adr_reports_no_improvement_honestly() -> None:
    text = _text(ADR)
    assert "没有改善" in text
    assert "70,453" in text


def test_adr_explains_why_the_breaker_cannot_help_here() -> None:
    text = _text(ADR)
    assert "只有一次调用" in text
