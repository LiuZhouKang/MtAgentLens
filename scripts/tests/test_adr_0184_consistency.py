# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0184: extracting the Claude Code tool set from its binary — four were missing.

The npm package ships a 373 MB compiled binary with no JS source, but the tool names
survive as strings:

    strings claude.exe | grep -oE "^(Bash|Read|Write|...)$" | sort -u

That yields 18 names, four of which the table did not know: `MultiEdit`,
`NotebookRead`, `BashOutput`, `KillShell`.

`MultiEdit` matters most — it mutates files like `Edit`, so omitting it hid a producer
from the root search, the same failure as ADR-0180's `Edit` omission.

Three sources now disagree on the "complete" set: captures (6), MASleuth scenario
definitions (9), Claude Code binary strings (18). None is complete, which is why the
module's own note says a profile-driven table is the follow-up.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0184-four-tools-were-missing-from-the-claude-set.md"
VOCAB = ROOT / "collector/src/responsibility/types/tool_vocabulary.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_four_tools_are_registered() -> None:
    source = _text(VOCAB)
    start = source.index("const SIDE_EFFECT_TOOLS")
    body = source[start : start + 2000]
    for name in ("MultiEdit", "NotebookRead", "BashOutput", "KillShell"):
        assert f'"{name}"' in body


def test_multiedit_is_a_file_mutation() -> None:
    source = _text(VOCAB)
    start = source.index("pub fn classify_file_effect")
    arms = source[start : start + 700]
    assert '"MultiEdit"' in arms
    assert "ToolFileEffect::Edit" in arms


def test_adr_records_the_three_sources() -> None:
    text = _text(ADR)
    assert "910" in text
    assert "18" in text


def test_adr_keeps_the_profile_driven_question_open() -> None:
    text = _text(ADR)
    assert "profile-driven" in text
