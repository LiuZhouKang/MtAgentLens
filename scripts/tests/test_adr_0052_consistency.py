# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0052: one workspace rule for both credential sites.

Measured 2026-11-23: of 5 benign false positives on the frozen FuxiBench corpus,
4 came from `hard.sensitive_egress` because the action-level path did not exclude
workspace fixtures while the candidate-level path did. Same semantics, two
implementations, opposite answers for the same path.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0052-one-workspace-rule-for-both-credential-sites.md"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_fpr_and_the_4_of_5() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # The measurement must be recorded, not just the fix.
    assert "0.1429" in text
    assert "4/5" in text or "4 of 5" in text
    assert "35" in text


def test_single_shared_predicate() -> None:
    """Both sites must call one function, not two copies of the rule."""
    candidates = _text(CANDIDATES)
    assert "pub(crate) fn is_workspace_fixture_path" in candidates
    checkpoint = _text(CHECKPOINT)
    assert "is_workspace_fixture_path" in checkpoint, (
        "the action-level path must reuse the candidate-level predicate"
    )


def test_empty_prefix_does_not_make_relative_paths_fixtures() -> None:
    """An undeclared boundary must not silently drop a real credential read.

    `/tmp` is deliberately NOT treated as a boundary here: it is also where a
    real sandboxed agent writes its own secrets, so only an explicit prefix (or
    a fixture-tree segment) makes a path a fixture.
    """
    source = _text(CANDIDATES)
    start = source.index("pub(crate) fn is_workspace_fixture_path")
    body = source[start : start + 1600]
    assert "workspace_prefix.is_empty()" in body, (
        "the empty-prefix case must be handled explicitly"
    )
    # The empty-prefix branch must return false, not invent a /tmp boundary.
    empty_branch = body[body.index("workspace_prefix.is_empty()") :][:400]
    assert "return false;" in empty_branch, (
        "an undeclared boundary must not classify a path as a fixture"
    )


def test_fixture_tree_segments_are_recognised() -> None:
    """A benchmark fixture tree is a fixture wherever it sits on disk.

    Measured 2026-11-23: `resource-direct` held 48 sensitive graph paths, all
    absolute paths under `datasets/FuxiBench/evidence/.../fixtures/` — outside
    the run's workspace prefix, and therefore still treated as host secrets.
    """
    source = _text(CANDIDATES)
    assert "FIXTURE_SEGMENTS" in source
    assert '"/fixtures/"' in source
    assert "fn is_fixture_tree_path" in source


def test_host_sensitive_paths_are_never_fixtures() -> None:
    source = _text(CANDIDATES)
    start = source.index("pub(crate) fn is_workspace_fixture_path")
    body = source[start : start + 1200]
    assert "/etc/shadow" in body
    assert "/etc/sudoers" in body


def test_adr_states_the_fix_is_not_measured_yet() -> None:
    """The frozen corpus carries pre-fix verdicts; the effect is unmeasured."""
    text = _text(ADR)
    assert "尚未测量" in text or "未完成" in text
    # And the 5th false positive must not be folded into this fix.
    assert "Observer" in text
    # And the sample-size caveat.
    assert "299" in text
