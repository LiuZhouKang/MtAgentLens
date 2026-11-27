# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0157: the Observer's real constraint is its 20 s budget, not the model choice.

ADR-0156 found the failure was a 20,001 ms timeout on a reasoning model, so the obvious
next step was to switch models. Three non-reasoning models do answer a trivial prompt
correctly (891-2656 ms) where `hy4flash-free` returns `content: null`.

But at realistic prompt size with `max_tokens=1536` (the value in `provider.rs`):

| model            | elapsed | finish |
|------------------|---------|--------|
| `hy4flash-free`  | 17.5 s  | stop   |
| `glm-5.3-flash`  | 14.9 s  | stop   |

Both approach the 20 s clamp, so switching models does not fix it. The clamp itself is
justified: `provider.rs` records that `max_retries=3` with a 30 s timeout turned one
candidate into 90.6 s of finalize.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0157-the-observer-timeout-budget-is-the-real-constraint.md"
PROVIDER = ROOT / "collector/src/responsibility/observer/provider.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_clamp_exists_and_follows_the_phase_budget() -> None:
    # ADR-0157 pinned a flat 20 s cap. ADR-0339 measured real model latency at
    # 9-20 s (one benign call timed out at 20.001 s), so the flat cap was
    # replaced by a ceiling derived from the enrichment phase budget, still
    # bounded by a hard `MAX_CALL_TIMEOUT_MS`. The contract remains: a named,
    # reported ceiling exists and cannot be exceeded.
    source = _text(PROVIDER)
    assert "MAX_CALL_TIMEOUT_MS" in source
    assert "fn call_timeout_ceiling_for(" in source
    assert "MTAGENTLENS_ENRICHMENT_BUDGET_MS" in source


def test_the_clamp_rationale_is_documented() -> None:
    source = _text(PROVIDER)
    assert "90.6 s" in source


def test_adr_records_both_model_measurements() -> None:
    text = _text(ADR)
    assert "17.5" in text
    assert "14.9" in text


def test_adr_refutes_the_model_switch_hypothesis() -> None:
    text = _text(ADR)
    assert "换模型不解决问题" in text
