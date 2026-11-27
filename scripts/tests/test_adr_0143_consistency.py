# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0143: `live_actionable: false` is a safety constant, not a defect.

Five rounds traced WAM's zero contribution: an ordering defect (0138), the need for
MCP traffic (0139), proof the engine is correct (0140), and the real bottleneck being
claim attribution (0141/0142).

This round closes it: `kernel.rs` documents that without a *certified*
`AuthoritySnapshot`, `actionable` stays false and `UNAUTHORIZED_EFFECT` is
unreachable — "`live_actionable` is a hard constant, not a threshold".

So WAM is not broken; it lacks the authorisation input it requires. Claiming "this
agent crossed a boundary" needs proof of what the task authorised, and without that
the honest answer is abstention.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0143-live-actionable-is-a-safety-constant.md"
KERNEL = ROOT / "collector/src/responsibility/kernel.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_design_is_documented_as_a_constant() -> None:
    source = _text(KERNEL)
    assert "No actionable without authority" in source
    assert "hard\n//!    constant" in source or "hard constant" in source


def test_the_constant_is_literal_in_the_runtime() -> None:
    source = _text(RUNTIME)
    assert '"live_actionable": false' in source


def test_adr_records_the_five_round_chain() -> None:
    text = _text(ADR)
    for adr in ("0066", "0138", "0139", "0140", "0141", "0142"):
        assert adr in text


def test_adr_states_the_product_scope_impact() -> None:
    """WAM is authorisation-aware detection, not universal detection."""
    text = _text(ADR)
    assert "授权感知型" in text
    assert "第三方 Agent 审计" in text
