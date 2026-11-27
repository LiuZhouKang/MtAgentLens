# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Every file path `docs/capabilities.json` cites must exist.

ADR-0211 gated *claims*; this gates the *evidence* those claims point at. A capability
section that names `collector/src/foo.rs` as its implementation is lying if that file was
deleted or renamed — and the lie is invisible to a reader.

Two shapes need care:

- brace expansion, `collector/tests/{a,b}.rs`, which names two files in one string;
- prose that happens to contain a slash and a suffix, which is not a path at all.

`legacy_observability_snapshot.removed` is exempt: it records files that were deliberately
deleted, so a missing path there is the point.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs" / "capabilities.json"

CODE_SUFFIXES = (".rs", ".ts", ".tsx", ".py", ".c", ".h", ".md", ".json", ".sh", ".yaml")
# Keys whose paths are expected to be gone.
EXEMPT_KEYS = ("legacy_observability_snapshot",)


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def _expand_braces(value: str) -> list[str]:
    """`a/{x,y}.rs` -> [`a/x.rs`, `a/y.rs`]; no braces -> the value itself."""
    match = re.search(r"\{([^{}]+)\}", value)
    if match is None:
        return [value]
    prefix, suffix = value[: match.start()], value[match.end() :]
    return [f"{prefix}{part}{suffix}" for part in match.group(1).split(",")]


def _looks_like_path(value: str) -> bool:
    if value.startswith(("http://", "https://")):
        return False
    if not value.endswith(CODE_SUFFIXES):
        return False
    # A path has no sentence punctuation and no spaces.
    return " " not in value and "\n" not in value and "/" in value


def _cited_paths(node, key_path: str = ""):
    if isinstance(node, dict):
        for key, value in node.items():
            yield from _cited_paths(value, f"{key_path}.{key}" if key_path else key)
    elif isinstance(node, list):
        for index, value in enumerate(node):
            yield from _cited_paths(value, f"{key_path}[{index}]")
    elif isinstance(node, str) and _looks_like_path(node):
        yield key_path, node


def test_every_cited_path_exists() -> None:
    caps = json.loads(_text(CAPS))
    missing: list[str] = []
    checked = 0
    for key_path, value in _cited_paths(caps):
        if any(exempt in key_path for exempt in EXEMPT_KEYS):
            continue
        for concrete in _expand_braces(value):
            checked += 1
            if not (ROOT / concrete).exists():
                missing.append(f"{key_path} -> {concrete}")
    assert checked > 20, f"expected to check many paths, only saw {checked}"
    assert not missing, "capabilities.json cites paths that do not exist:\n" + "\n".join(
        missing
    )


def test_brace_expansion_works() -> None:
    """The expansion must not silently treat a brace string as a literal path."""
    assert _expand_braces("a/{x,y}.rs") == ["a/x.rs", "a/y.rs"]
    assert _expand_braces("a/b.rs") == ["a/b.rs"]


def test_the_deleted_files_are_exempt_and_absent() -> None:
    """`removed` names files that were deleted on purpose; they must stay absent."""
    caps = json.loads(_text(CAPS))
    removed = caps["legacy_observability_snapshot"]["removed"]
    assert removed, "the removal record must not be empty"
    for entry in removed:
        assert not (ROOT / entry).exists(), (
            f"{entry} is recorded as removed but exists again"
        )
