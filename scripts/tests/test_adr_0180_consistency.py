# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0180: the root search accepted one tool name — 27,174/27,175 claims abstained.

`CURRENT-EVIDENCE.md` records that the attribution layer reports `root_unknown` for
27,174 of 27,175 claims. The cause was a single equality check: only intents whose
`tool_name` was exactly `"Write"` could be a file producer.

Measured over 30 frozen runs, the agents used `Bash` 605 times, `Read` 301, `Edit` **20**
and `Write` only **2** — so `Edit`, a genuine file mutation, was excluded outright.

A second layer: `tool_name` is the native protocol name with no normalization, and
MASleuth scenarios use `read_file`/`write_file`/`run_shell` instead of Claude Code's
`Read`/`Write`/`Bash`. Accepting only one spelling fixes one agent and leaves the other
abstaining.

`is_file_mutating_tool` now accepts both spellings. `Bash`/`run_shell` stay excluded
because a shell redirection target is not a structured argument, so accepting it would
produce roots the evidence cannot support.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0180-the-root-search-accepted-one-tool-name.md"
ATTRIBUTION = ROOT / "collector/src/responsibility/claims/attribution.rs"
VOCAB = ROOT / "collector/src/responsibility/types/tool_vocabulary.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def _classify_match_arms() -> str:
    """The `match` arms of `classify_file_effect`, without surrounding prose."""
    source = _text(VOCAB)
    start = source.index("pub fn classify_file_effect")
    open_brace = source.index("match tool_name {", start)
    close_brace = source.index("\n    }\n", open_brace)
    return source[open_brace:close_brace]


def test_the_predicate_covers_both_namings() -> None:
    """ADR-0181 moved the predicate into `tool_vocabulary`; the requirement is the
    same."""
    arms = _classify_match_arms()
    # ADR-0182 removed the guessed snake_case spellings; the observed ones remain.
    for name in ('"Write"', '"Edit"', '"NotebookEdit"', '"read_file"'):
        assert name in arms, f"{name} must be accepted"


def test_shell_is_deliberately_excluded() -> None:
    arms = _classify_match_arms()
    assert '"Bash"' not in arms
    assert '"run_shell"' not in arms


def test_the_root_search_uses_the_predicate() -> None:
    source = _text(ATTRIBUTION)
    assert "tool_vocabulary::is_file_mutating_tool(&intent.tool_name)" in source


def test_adr_records_the_measured_distribution() -> None:
    text = _text(ADR)
    assert "605" in text
    assert "27,174" in text


def test_adr_names_the_deeper_problem() -> None:
    """No tool-semantics normalization layer is the root cause."""
    text = _text(ADR)
    assert "没有工具语义归一化层" in text
