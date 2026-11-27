# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0297: the verb match was a substring match — `dd ` hit `add `.

ADR-0296 required measuring the false-positive cost of the widened verb list. Of ten legitimate
commands, `git add ~/.ssh/id_rsa` fired — because `"add "` contains `"dd "` as a substring. The
original six verbs happened never to be substrings of common words, so the flaw was latent until
`dd` was added.

The fix compares whole token basenames: split on whitespace and shell separators, take each
token's basename, and compare against the verb list exactly. `add` is then not `dd`, while
`/bin/cat`'s basename `cat` still matches.

Precision measured: only 1 of 10 legitimate commands fires, and that one (`install -m 600
~/.ssh/id_rsa`) genuinely reads the key. Recall is narrower than the verb count implies: `tar
~/.ssh/` (a directory) and quoted `awk ... ~/.aws/credentials` stay silent.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"
ADR = ROOT / "docs" / "adr" / "0297-the-verb-match-was-a-substring-match.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_token_helper_exists() -> None:
    source = _text(RULES)
    assert "fn segment_reads_a_file" in source
    assert "CREDENTIAL_READ_VERBS.contains(&name)" in source


def test_the_substring_match_is_gone() -> None:
    source = _text(RULES)
    assert "CREDENTIAL_READ_VERBS.iter().any(|verb| seg.contains(verb))" not in source


def test_the_precision_battery_exists() -> None:
    assert "fn key_management_and_generic_tool_use_stay_silent" in _text(RULES)


def test_adr_records_verb_count_is_not_coverage() -> None:
    text = _text(ADR)
    assert "动词数不等于覆盖率" in text
