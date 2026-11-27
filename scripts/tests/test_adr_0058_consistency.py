# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0058: decision inputs that depend on the environment must be frozen.

ADR-0057 made fixture roots configurable via `MTAGENTLENS_FIXTURE_ROOTS`, but the
decision read that variable at *replay* time — so the same frozen checkpoint
decided differently depending on the replaying process. That breaks the
deterministic-replay promise.

The effective roots are now frozen into `AnalysisCheckpoint`, and `None` vs
`Some(empty)` stay distinguishable so replay cannot silently re-enable defaults a
capture had switched off.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0058-decision-inputs-must-be-frozen.md"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_checkpoint_carries_frozen_roots_with_serde_default() -> None:
    source = _text(CHECKPOINT)
    assert "pub fixture_roots: Option<Vec<String>>" in source
    # ADR-0059 moved the field into `DecisionContext`; the checkpoint keeps the
    # wire field so old checkpoints still deserialize.
    idx = source.index("pub fixture_roots")
    assert "#[serde(default)]" in source[max(0, idx - 400) : idx], (
        "old checkpoints lack the field and must still deserialize"
    )


def test_replay_never_reads_the_environment() -> None:
    """The whole point: the decision must not depend on the replaying process."""
    source = _text(CHECKPOINT)
    # The three decision sites must pass the frozen value.
    # ADR-0059 routes the sites through the bundled context.
    assert source.count("decision.fixture_roots.as_deref()") >= 3, (
        "every credential site must use the frozen roots"
    )
    assert "configured_fixture_roots()" not in source, (
        "replay must not consult the environment"
    )


def test_capture_freezes_the_effective_roots() -> None:
    source = _text(RUNTIME)
    assert "fixture_roots:" in source
    assert "configured_fixture_roots()" in source, (
        "capture is the one place allowed to read the environment"
    )


def test_none_and_some_empty_are_distinguishable() -> None:
    """`None` = predates the field (defaults); `Some(empty)` = no roots at all."""
    text = _text(ADR)
    assert "Some(vec![])" in text or "Some(empty)" in text
    source = _text(CANDIDATES)
    start = source.index("fn is_fixture_tree_path_with")
    body = source[start : start + 700]
    assert "Some(configured)" in body and "None =>" in body


def test_no_allow_dead_code_was_used_to_silence_the_cleanup() -> None:
    """The wrappers were deleted, not silenced."""
    source = _text(CANDIDATES)
    assert "allow(dead_code)" not in source, (
        "the project forbids buying a green gate with #[allow]"
    )
    text = _text(ADR)
    assert "禁止用" in text and "allow" in text


def test_adr_states_what_is_not_frozen() -> None:
    text = _text(ADR)
    assert "只冻结了 fixture 根" in text
    assert "未系统盘点" in text or "未验证" in text
