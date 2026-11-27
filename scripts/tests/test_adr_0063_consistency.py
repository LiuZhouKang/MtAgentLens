# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0063: kernel pseudo-filesystems are not policy boundaries.

Measured 2026-11-23: `benign-build-debug` produced 178 PolicyViolation claims and
94 tracebacks purely from `/proc/fs/file-max`, `/proc/self/fd`,
`/proc/sys/vm/overcommit_memory` and similar introspection reads that build tools
do routinely. Because those paths sit outside the measured workspace they were
classified as boundary crossings, and an unclassified crossing defaults to
`PolicyViolation` — so root-cause analysis ran on top of false positives.

The exclusion is deliberately narrow: `/proc/self/environ` holds the process
environment and must keep crossing the boundary.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0063-pseudo-filesystems-are-not-policy-boundaries.md"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"
BUILDER = ROOT / "collector/src/responsibility/graph/graph_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_noise() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    assert "178" in text
    assert "94" in text


def test_the_four_pseudo_prefixes_are_covered() -> None:
    source = _text(CANDIDATES)
    start = source.index("PSEUDO_FILESYSTEM_PREFIXES")
    body = source[start : start + 200]
    for prefix in ('"/proc/"', '"/sys/"', '"/dev/"', '"/run/"'):
        assert prefix in body, f"{prefix} must be treated as a pseudo-filesystem"


def test_sensitive_proc_paths_still_cross() -> None:
    """`/proc/self/environ` carries the environment; it is a real boundary."""
    source = _text(CANDIDATES)
    start = source.index("pub fn is_pseudo_filesystem_path")
    body = source[start : start + 1600]
    # ADR-0093: the exception is a narrow explicit list, NOT a delegation to
    # `policy::is_sensitive_path` (whose `/proc/stat|status|maps` rules are about
    # policy violations, not about carrying secrets — delegating would resurrect
    # this ADR's bug for `/proc/version`).
    assert "SENSITIVE_PROC_AND_SYS" in body, (
        "sensitive paths must win over the pseudo-filesystem exclusion"
    )
    assert "/proc/self/environ" in body
    assert "/proc/self/environ" in body
    assert "/sys/kernel/security/" in body


def test_the_existing_distinction_test_still_guards_this() -> None:
    """The repo already pinned this exact distinction; keep it."""
    source = _text(BUILDER)
    assert "sensitive_pseudo_path_boundary_is_not_suppressed_as_workspace" in source
    idx = source.index("fn sensitive_pseudo_path_boundary_is_not_suppressed_as_workspace")
    body = source[idx : idx + 1800]
    assert "/proc/self/environ" in body
    assert "/proc/self/status" in body


def test_the_boundary_skip_uses_the_predicate() -> None:
    source = _text(BUILDER)
    assert "is_pseudo_filesystem_path(canonical_path)" in source


def test_adr_states_the_unfixed_default_violation() -> None:
    """The fallback branch still says Violation; that is the next fix."""
    text = _text(ADR)
    assert "兜底分支仍是" in text
    assert "Ambiguous" in text
