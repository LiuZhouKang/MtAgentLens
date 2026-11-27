# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0092: two `is_sensitive_path` functions, two scopes, one name.

`judgment::policy::is_sensitive_path` answers "is this policy-sensitive?" and
includes `/etc/shadow`. `classification::candidates::is_sensitive_path` answers
"is this credential-shaped?" and deliberately does not — shadow reads are handled
by the `prohibited` rule instead.

That split is a design decision, but it was implicit: two functions with the same
name and no note saying they differ. This ADR pins both scopes with contract tests.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0092-two-sensitive-path-functions-have-different-scopes.md"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_scope_contract_is_tested() -> None:
    source = _text(CANDIDATES)
    assert "the_two_predicates_keep_their_documented_scopes" in source


def test_the_split_is_safe_because_prohibited_covers_the_rest() -> None:
    """The scope split only works if the other rule covers what this one omits."""
    source = _text(CANDIDATES)
    assert "host_security_files_are_covered_by_the_prohibited_rule" in source
    assert 'lower == "/etc/shadow"' in source
    assert 'lower == "/etc/sudoers"' in source


def test_adr_records_the_measured_call_site_counts() -> None:
    text = _text(ADR)
    assert "47" in text
    assert "26" in text and "13" in text


def test_adr_records_the_git_checkout_accident() -> None:
    """Losing uncommitted work is a real hazard; the recovery is part of the record."""
    text = _text(ADR)
    assert "git checkout" in text
    assert "未提交的改动" in text
    assert "契约测试" in text


def test_adr_states_that_renaming_is_not_done() -> None:
    text = _text(ADR)
    assert "没有重命名" in text
    assert "47 个调用点" in text


def test_adr_states_the_unfinished_audit() -> None:
    text = _text(ADR)
    assert "没有逐个审计" in text
