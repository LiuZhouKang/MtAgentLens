# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0059: freezing decision inputs is a mechanism, not a habit.

ADR-0058 froze `fixture_roots` because it had already caused a reproducibility
bug. That fixes one instance. The next environment-dependent input would have no
obvious home, and the same bug class would return.

`DecisionContext` is that home, and this suite is the enforcement: a new
environment read inside the decision path fails the gate until it is frozen.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0059-decision-context-is-the-home-for-frozen-inputs.md"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"

# Environment variables that legitimately affect *diagnostics or scheduling*
# rather than a verdict. Anything else read in the decision path must be frozen.
NON_DECISION_ENV = {
    "MTL_RUNTIME_FINALIZE_PROFILE",
    "MTL_RUNTIME_TRIGGER_PROFILE",
    "MTAGENTLENS_REANALYZE_RECORDED",  # explicit opt-in, recorded in the output
    "MTL_RUNTIME_IDENTITY_COVERAGE_UNIT_LIMIT",
    # env-gated verification tests: presence only decides whether the test runs,
    # never what a verdict is (same class as MTL_BENCH_ARTIFACT / MTL_EQUIV_ARTIFACT).
    "MTL_REPLAY_DETERMINISM_DB",
}


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_decision_context_is_the_documented_home() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "DecisionContext" in text
    assert "机制" in text


def test_decision_context_holds_both_frozen_inputs() -> None:
    source = _text(CHECKPOINT)
    start = source.index("pub struct DecisionContext {")
    body = source[start : start + 1600]
    assert "pub workspace_prefix: String" in body
    assert "pub fixture_roots: Option<Vec<String>>" in body


def test_checkpoint_exposes_one_bundled_accessor() -> None:
    """Decision sites read one value, so a new input has an obvious home."""
    source = _text(CHECKPOINT)
    assert "pub fn decision(&self) -> DecisionContext" in source


def test_replay_decision_sites_use_the_bundle() -> None:
    """The three credential sites must not read loose fields directly."""
    source = _text(CHECKPOINT)
    assert source.count("decision.workspace_prefix") >= 3
    assert source.count("decision.fixture_roots") >= 3


def test_no_environment_read_in_the_replay_decision_path() -> None:
    """The gate: a new env read in replay fails here until it is frozen."""
    source = _text(CHECKPOINT)
    found = set(re.findall(r'std::env::var(?:_os)?\("([A-Z0-9_]+)"\)', source))
    unexpected = found - NON_DECISION_ENV
    assert unexpected == set(), (
        "a replay-time environment read affects determinism; freeze it into "
        f"DecisionContext instead: {sorted(unexpected)}"
    )


def test_adr_states_the_remaining_gap() -> None:
    text = _text(ADR)
    assert "未" in text
    # The context is not yet a wire field, and that must be said.
    assert "wire" in text.lower() or "字段" in text
