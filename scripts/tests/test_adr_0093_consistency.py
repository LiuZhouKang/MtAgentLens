# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0093: rename so misuse is a compile error.

ADR-0092 pinned the two `is_sensitive_path` scopes with tests, but misuse still
compiled. Renaming the candidate-side one to `is_credential_file_path` makes the
wrong call fail to build.

The rename immediately exposed two places that had been working by import-context
coincidence — both caught by existing tests.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0093-rename-makes-misuse-a-compile-error.md"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_rename_is_complete() -> None:
    source = _text(CANDIDATES)
    assert "pub fn is_credential_file_path" in source
    definition = "pub fn " + "is_sensitive_path" + "(path"
    assert definition not in source


def test_the_guard_test_exists() -> None:
    source = _text(CANDIDATES)
    assert "only_the_policy_predicate_is_named_is_sensitive_path" in source


def test_the_policy_predicate_keeps_its_name() -> None:
    policy = ROOT / "collector/src/responsibility/judgment/policy.rs"
    assert "pub(crate) fn is_sensitive_path" in _text(policy)


def test_adr_records_the_two_misuses_the_rename_exposed() -> None:
    text = _text(ADR)
    assert "/proc/self/environ must cross a boundary" in text
    assert "靠名字巧合工作" in text


def test_adr_keeps_the_pseudo_fs_list_explicit() -> None:
    """Delegating to the policy predicate would resurrect the ADR-0063 bug."""
    text = _text(ADR)
    assert "保留显式列表" in text
    assert "ADR-0063" in text


def test_adr_states_the_remaining_same_name_risks() -> None:
    text = _text(ADR)
    assert "is_workspace_path" in text
    assert "is_credential_path" in text
