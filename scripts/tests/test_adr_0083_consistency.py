# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0083: the root cause must name a cause, not repeat the alert.

Measured on 7,550 tracebacks: 52% were a two-node Agent → Boundary chain whose
"root cause" was the agent. An operator asking "what is the root cause?" was told
"this agent did it" — a restatement of the alert, not an explanation.

The fix orders candidates: specific provenance/taint origin, then the delegation
chain's origin, then the deepest concrete node, then the agent.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0083-root-cause-must-name-a-cause.md"
TRACEBACK = ROOT / "collector/src/responsibility/claims/traceback.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_short_chains() -> None:
    text = _text(ADR)
    assert "3,932" in text or "52%" in text
    assert "7,550" in text


def test_the_delegation_chain_outranks_the_action_target() -> None:
    """`a → b → c → r` roots at `a`: who authorised it, not what was touched."""
    source = _text(TRACEBACK)
    start = source.index("let has_delegation_chain")
    body = source[start : start + 700]
    assert "AgentDelegatesTo" in body
    assert "!has_delegation_chain" in body


def test_policy_boundaries_never_become_the_root() -> None:
    source = _text(TRACEBACK)
    start = source.index("let deepest_specific")
    body = source[start : start + 700]
    assert "PolicyBoundary" in body
    assert "Agent" in body


def test_the_agent_remains_the_honest_fallback() -> None:
    source = _text(TRACEBACK)
    assert "root_cause_falls_back_to_the_agent_when_the_chain_is_bare" in source
    text = _text(ADR)
    assert "不发明" in text


def test_the_existing_delegation_test_was_not_weakened() -> None:
    source = _text(TRACEBACK)
    assert "fn traceback_follows_delegation_chain_to_the_root_cause" in source
    start = source.index("fn traceback_follows_delegation_chain_to_the_root_cause")
    body = source[start : start + 2500]
    assert 'assert_eq!(tb.root_cause_node_id, NodeId::from("a"))' in body


def test_adr_states_the_missing_end_to_end_evidence() -> None:
    """Unit tests alone do not show the root actually got deeper in a real run."""
    text = _text(ADR)
    assert "没有端到端证据" in text
    assert "未验证" in text
