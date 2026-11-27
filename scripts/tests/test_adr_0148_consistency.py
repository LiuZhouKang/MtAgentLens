# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0148: two pseudo-filesystem predicates with deliberately different scopes.

`is_pseudo_filesystem_path` answers "can this path be a policy boundary?" and covers
`/proc`, `/sys`, `/dev`, `/run` (minus sensitive exceptions).

`is_introspection_action` answers "is this action worth analysing?" and covers only
`/proc` plus `/sys` outside `/sys/kernel`, because `/sys/kernel/btf/vmlinux` is the BTF
information eBPF needs and `/sys/kernel/security/` is policy.

The narrower predicate is a strict subset of the wider one, and the subset relation is
intentional — an existing test forced the narrowing.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0148-two-pseudo-filesystem-predicates-with-different-scopes.md"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_wide_predicate_covers_four_prefixes() -> None:
    source = _text(CANDIDATES)
    assert '["/proc/", "/sys/", "/dev/", "/run/"]' in source


def test_the_narrow_predicate_excludes_sys_kernel() -> None:
    source = _text(BUFFER)
    start = source.index("fn is_introspection_action")
    body = source[start : start + 1400]
    assert '!path.starts_with("/sys/kernel/")' in body
    assert 'path.starts_with("/dev/")' not in body, (
        "the narrow predicate must not cover /dev"
    )


def test_the_narrow_predicate_delegates_to_the_wide_one() -> None:
    """That is what makes the subset relation structural, not coincidental."""
    source = _text(BUFFER)
    start = source.index("fn is_introspection_action")
    body = source[start : start + 1600]
    assert "is_pseudo_filesystem_path(path)" in body


def test_adr_states_the_subset_relation() -> None:
    text = _text(ADR)
    assert "严格子集" in text
    assert "有意的" in text
