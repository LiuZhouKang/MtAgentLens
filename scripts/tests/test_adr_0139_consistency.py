# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0139: WAM requires MCP traffic — structurally unavailable for non-MCP agents.

The chain: ADR-0066 found zero WAM verdict tokens; ADR-0138 attributed it first to
an ordering defect, then to an unconfigured `authenticated_runtime`. This round
found the structural reason: WAM's S1/S2 layers need MCP protocol frames
(`_meta.g0_dispatch_ref`), and the capture under test has **zero** mcp-related
actions — Claude Code calls tools through local processes and HTTP, never MCP.

So WAM is not "disabled"; its inputs do not exist for this class of agent. That is
a scope statement, not a defect, and it must be documented — otherwise users would
expect `MTAGENTLENS_AUTHORITY_KEY` alone to enable it.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0139-wam-requires-mcp-traffic.md"
G0 = ROOT / "collector/src/responsibility/wam/g0.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_source_states_the_gap_is_honest() -> None:
    """The module documents that S1 is not L3 capture."""
    source = _text(G0)
    assert "L3 model-output capture" in source
    assert "**not**" in source
    assert "ProposalCaptureMissing" in source


def test_adr_records_the_zero_mcp_measurement() -> None:
    text = _text(ADR)
    assert "30,705" in text
    assert "40,385" in text
    assert "**0**" in text


def test_adr_frames_it_as_scope_not_defect() -> None:
    text = _text(ADR)
    assert "不是\"未启用\"，是\"输入不存在\"" in text or "输入不存在" in text
    assert "适用范围" in text


def test_adr_keeps_the_open_question() -> None:
    """Whether the WAM engine itself works is untested."""
    text = _text(ADR)
    assert "合成的 MCP 帧" in text
