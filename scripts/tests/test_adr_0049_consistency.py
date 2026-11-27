# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0049: phase-2 Observer review must be bounded.

Measured 2026-11-23: `checkpoint_written` landed 90.6 s after `flushed`, because
`env/config/observer.toml` carried `timeout_ms = 30000` / `max_retries = 3` and
hyper's connect phase is not interruptible by `tokio::time::timeout`, so one
call took the full 30 s and the retry loop tripled it.

The fix has two halves — a load-time ceiling on the config, and a phase budget —
and both must stay fail-closed: an exhausted budget leaves candidates pending
(→ Uncertain), never assumed safe.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0049-phase2-observer-must-be-bounded.md"
PROVIDER = ROOT / "collector/src/responsibility/observer/provider.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_90_seconds() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # The measurement and its exact stage must be recorded.
    assert "90.6" in text or "90,639" in text
    assert "checkpoint_written" in text
    # Both root-cause layers.
    assert "observer.toml" in text
    assert "hyper" in text
    # And the unclosed part.
    assert "未闭合" in text


def test_config_ceilings_exist_and_are_reported() -> None:
    source = _text(PROVIDER)
    assert "MAX_CALL_TIMEOUT_MS" in source
    assert "MAX_RETRIES_CEILING" in source
    # A clamp must be announced, never silent: silently rewriting operator
    # configuration is not acceptable.
    assert "[observer:config]" in source
    assert "clamped to" in source


def test_phase_budget_defaults_and_can_be_disabled() -> None:
    source = _text(RUNTIME)
    assert "MTAGENTLENS_PHASE2_OBSERVER_BUDGET_MS" in source
    start = source.index("fn phase2_observer_budget")
    body = source[start : start + 500]
    assert "60_000" in body, "the default budget must be explicit"
    assert "(millis > 0)" in body, "0 must disable the budget (offline replay)"


def test_exhausted_budget_is_fail_closed() -> None:
    """An overrunning review leaves candidates pending, never assumed safe."""
    source = _text(RUNTIME)
    idx = source.index("observer budget exhausted")
    block = source[idx : idx + 900]
    assert "ObserverFailed" in block, (
        "an exhausted budget must record a failed review, not a safe one"
    )
    assert "unreviewed" in block


def test_deadline_can_interrupt_an_in_flight_attempt() -> None:
    """A between-batch check alone cannot bound a single 90 s batch."""
    source = _text(RUNTIME)
    assert "tokio::time::timeout_at" in source
