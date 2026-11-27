# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0050: the Observer stays, the path to it becomes bounded.

Measured 2026-11-23: `observer_*` accounted for 46 of 111 verdict provenance
tokens, so removing the judge would turn Uncertain into Safe (a dangerous false
negative). Instead a circuit breaker bounds the dependency: an open circuit is
treated exactly like a failed review, never like a safe one.

Result: finalize 90,639 ms -> 13,524 ms with full Phase-2 output.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0050-observer-circuit-breaker.md"
CIRCUIT = ROOT / "collector/src/responsibility/observer/circuit.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"
PROVIDER = ROOT / "collector/src/responsibility/observer/provider.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_why_removal_was_rejected() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # The measured value of the judge must be recorded, or a future reader
    # would re-open the "just delete it" option without the number.
    assert "46/111" in text or "46 of 111" in text
    assert "移除" in text
    # And the improvement.
    assert "13,524" in text or "13,555" in text


def test_three_state_semantics_exist() -> None:
    source = _text(CIRCUIT)
    for state in ("Closed", "Open", "HalfOpen"):
        assert state in source, f"CircuitState must model {state}"
    assert "pub fn allow" in source
    assert "pub fn record_success" in source
    assert "pub fn record_failure" in source


def test_open_circuit_never_changes_the_answer() -> None:
    """A tripped breaker is a failed review, not a safe verdict."""
    adr = _text(ADR)
    assert "从不决定答案" in adr or "never decides the answer" in adr
    runtime = _text(RUNTIME)
    # Both call sites must record a failure observation, not silence.
    assert "observer circuit open" in runtime
    assert "observer circuit open after repeated failures" in runtime
    # And the phase-2 branch must emit ObserverFailed (fail-closed).
    idx = runtime.index("observer circuit open after repeated failures")
    block = runtime[max(0, idx - 700) : idx + 200]
    assert "ObserverFailed" in block


def test_both_call_sites_are_gated() -> None:
    """phase-1 and phase-2 both sit on the analysis path; both need the gate."""
    runtime = _text(RUNTIME)
    assert runtime.count("observer_circuit.allow()") >= 2, (
        "the breaker must gate both the streaming classifier and phase-2 review"
    )
    assert "observer_circuit.record_success()" in runtime
    assert "observer_circuit.record_failure()" in runtime


def test_max_tokens_choice_is_documented_not_magic() -> None:
    """The response budget decides latency and usability; it must stay bounded and explained."""
    source = _text(PROVIDER)
    assert "fn observer_max_tokens" in source
    assert '"max_tokens": max_tokens' in source
    idx = source.index("fn observer_max_tokens")
    block = source[max(0, idx - 800) : idx + 1_200]
    assert "truncated" in block and "candidate" in block, (
        "the scaling rationale must record the truncation failure mode"
    )
    assert "usable" in block or "nothing" in block, (
        "the earlier 512 failure mode must remain recorded"
    )


def test_circuit_is_per_run_not_global() -> None:
    adr = _text(ADR)
    assert "per-run" in adr or "每个 run 独立" in adr
