# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Key semantic predicates must have exactly one definition (ADR-0131).

Six times this project paid for the same pattern: one semantic, several
implementations, drifting apart.

| ADR      | semantic          | where it went wrong                     |
|----------|-------------------|-----------------------------------------|
| 0052/53  | credential paths  | two implementations                     |
| 0087     | root-cause nodes  | disagreed with the boundary filter      |
| 0090     | pseudo-filesystem | intent-level PBC missed the filter      |
| 0121     | pseudo-filesystem | replay did not filter frozen edges      |
| 0127/28  | byte semantics    | WAM adapter judged by action type       |
| 0129     | byte semantics    | attribution still had the original code |

Each was found by reading code, never by a check. This module is that check: a
predicate whose meaning must be identical everywhere is allowed exactly one
definition, and CI enforces it.

Adding a legitimate second definition means either extracting a shared function
(preferred) or listing it here with a reason.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
COLLECTOR = ROOT / "collector/src"

# Predicates whose meaning must be identical at every call site.
SINGLE_DEFINITION = (
    # Credential / boundary predicates.
    "is_sensitive_path",
    "is_credential_file_path",
    "is_pseudo_filesystem_path",
    "is_workspace_path",
    "is_fixture_tree_path_with",
    "inside_measured_workspace",
    "is_system_resolution_file",
    "is_build_artifact_path",
    "normalize_path_for_policy",
    # Byte-witness predicates (ADR-0127..0130).
    "byte_count",
    "is_byte_witness",
    "action_bytes",
    "complete_action_path",
    # Egress guards (ADR-0132/0133).
    "task_names_transfer_destination",
    "task_names_a_sensitive_read",
    "task_authorizes_bulk_egress",
    # Introspection filter (ADR-0146).
    "is_introspection_action",
)


def _rust_sources() -> list[Path]:
    return sorted(COLLECTOR.rglob("*.rs"))


def _definition_pattern(name: str) -> re.Pattern[str]:
    """Match a real `fn name(` definition, not a mention in a string or comment.

    Not anchored to the line start: a definition can appear after `mod x {` on the
    same line, and an anchored pattern silently missed those (caught by this
    module's own self-test). The word boundary before `fn`, plus the required
    open paren, keeps prose and string literals out.
    """
    return re.compile(
        rf"\bfn\s+{re.escape(name)}\s*\(",
    )


def _strip_test_modules(source: str) -> str:
    """Drop `#[cfg(test)] mod tests { ... }` so test helpers do not count."""
    marker = "#[cfg(test)]"
    out = []
    index = 0
    while True:
        found = source.find(marker, index)
        if found < 0:
            out.append(source[index:])
            break
        out.append(source[index:found])
        # Skip to the matching closing brace of the following `mod` block.
        brace = source.find("{", found)
        if brace < 0:
            break
        depth = 0
        position = brace
        while position < len(source):
            if source[position] == "{":
                depth += 1
            elif source[position] == "}":
                depth -= 1
                if depth == 0:
                    position += 1
                    break
            position += 1
        index = position
    return "".join(out)


def _definition_sites(name: str) -> list[tuple[Path, int]]:
    pattern = _definition_pattern(name)
    sites: list[tuple[Path, int]] = []
    for path in _rust_sources():
        text = _strip_test_modules(path.read_text(encoding="utf-8"))
        for match in pattern.finditer(text):
            line = text.count("\n", 0, match.start()) + 1
            sites.append((path.relative_to(ROOT), line))
    return sites


def test_every_listed_predicate_has_exactly_one_definition() -> None:
    offenders: list[str] = []
    for name in SINGLE_DEFINITION:
        sites = _definition_sites(name)
        if len(sites) != 1:
            rendered = ", ".join(f"{path}:{line}" for path, line in sites) or "none"
            offenders.append(f"{name}: {len(sites)} definition(s) — {rendered}")
    assert not offenders, (
        "a predicate with two definitions will drift (see the six ADRs above); "
        "extract a shared function or update this list with a reason:\n  "
        + "\n  ".join(offenders)
    )


def test_the_check_itself_detects_a_duplicate(tmp_path: Path) -> None:
    """Guard against the check silently passing because the regex is wrong."""
    sample = tmp_path / "sample.rs"
    sample.write_text(
        "pub fn is_sensitive_path(p: &str) -> bool { false }\n"
        "mod other { pub(crate) fn is_sensitive_path(p: &str) -> bool { true } }\n"
        "#[cfg(test)]\nmod tests { fn is_sensitive_path() {} }\n",
        encoding="utf-8",
    )
    pattern = _definition_pattern("is_sensitive_path")
    kept = _strip_test_modules(sample.read_text(encoding="utf-8"))
    matches = pattern.findall(kept)
    assert len(matches) == 2, "the pattern must see both real definitions"
    assert "mod tests" not in kept, "test modules must be stripped"
