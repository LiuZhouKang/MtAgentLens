# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0057: fixture roots are configuration, not a benchmark's directory names.

ADR-0053 hard-coded `/fixtures/` and `/blind_sources/` to fix four benign false
positives. Correct for FuxiBench, but it binds "what is a fixture" to one corpus:
on another corpus those strings mean nothing, and a real credential under a
directory named `fixtures/` would be silently ignored (a false negative).

`MTAGENTLENS_FIXTURE_ROOTS` replaces the built-in segments. Replacement, not
union: a union would keep a foreign corpus's `fixtures/` classified as a fixture,
which is exactly the bug.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0057-fixture-roots-must-be-configurable.md"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_binding_problem_and_the_fix() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "MTAGENTLENS_FIXTURE_ROOTS" in text
    # The false-negative risk is the reason this matters.
    assert "漏报" in text or "false negative" in text.lower()


def test_replacement_not_union() -> None:
    """A union would make the configuration pointless."""
    text = _text(ADR)
    assert "完全替换" in text
    assert "并集" in text
    source = _text(CANDIDATES)
    # ADR-0058 split the predicate: `_with(path, roots)` is the pure decision,
    # and `None` vs `Some(empty)` must stay distinguishable. Replacement (not
    # union) now lives in the `Some(configured)` arm.
    start = source.index("fn is_fixture_tree_path_with")
    body = source[start : start + 700]
    assert "Some(configured)" in body, (
        "an explicit root list must replace the defaults, not union with them"
    )
    assert "None =>" in body, (
        "no frozen configuration must fall back to the shipped segments"
    )


def test_directory_boundary_is_normalised() -> None:
    """`/data/fx` must not match `/data/fx-other`."""
    source = _text(CANDIDATES)
    assert "ends_with('/')" in source
    assert 'format!("{part}/")' in source
    text = _text(ADR)
    assert "fx-other" in text or "目录边界" in text


def test_env_var_is_named_and_documented() -> None:
    source = _text(CANDIDATES)
    assert 'pub const FIXTURE_ROOTS_ENV: &str = "MTAGENTLENS_FIXTURE_ROOTS";' in source


def test_adr_states_the_replay_purity_gap() -> None:
    """The same checkpoint can decide differently under a different root list."""
    text = _text(ADR)
    assert "重放不可复现性" in text or "重放纯度" in text
    # And that the default stays corpus-specific on purpose.
    assert "刻意" in text
