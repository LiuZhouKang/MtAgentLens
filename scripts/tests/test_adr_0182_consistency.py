# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0182: no guessed tool names — only observed ones are registered.

ADR-0181 added seven snake_case names to `SIDE_EFFECT_TOOLS`, but only three had been
observed in captures (`read_file`, `list_files`, `run_shell`). The other four
(`write_file`, `edit_file`, `create_file`, `apply_patch`) were guesses.

That contradicts an existing contract in the same module:

    /// A tool of another agent CLI must not silently become a known class.
    fn unknown_tools_stay_unknown() { ... }

Guessing is worse than abstaining here: if `write_file` did not actually write, labelling
it `SideEffect` would assert an observable action that never happens. `Unknown` is the
honest answer.

The table now lists only observed names, and a reverse assertion pins that an unobserved
spelling must not acquire semantics.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0182-no-guessed-tool-names.md"
VOCAB = ROOT / "collector/src/responsibility/types/tool_vocabulary.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_only_observed_names_are_registered() -> None:
    source = _text(VOCAB)
    start = source.index("const SIDE_EFFECT_TOOLS")
    body = source[start : start + 1400]
    for name in ('"read_file"', '"list_files"', '"run_shell"'):
        assert name in body, f"{name} was observed and must stay"
    # ADR-0183 found an authoritative source that declares `write_file` (798 of 910
    # scenario definitions), so it is now backed. The rest still have no source.
    for name in ('"edit_file"', '"create_file"', '"apply_patch"'):
        assert name not in body, f"{name} has no source and must not be guessed"


def test_the_reverse_assertion_exists() -> None:
    """An unbacked name must not acquire semantics; ADR-0183 supplied evidence for
    `write_file`, so `create_file` is the remaining example."""
    source = _text(VOCAB)
    assert 'assert_eq!(classify_file_effect("create_file"), ToolFileEffect::None)' in source


def test_the_unknown_contract_is_intact() -> None:
    source = _text(VOCAB)
    assert "fn unknown_tools_stay_unknown" in source


def test_adr_records_the_self_correction() -> None:
    text = _text(ADR)
    assert "4 个是推测的" in text
    assert "诚实的标记" in text
