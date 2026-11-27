# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0282: no observed false positives from the command-line rules.

Splitting the 204 local captures by directory name into "probably benign" (35) and the rest
(169) put four `command_credential_read` alerts in the benign group — the only false-positive
candidates.

Checking each one, all four read a real credential: `cat /etc/shadow` once and
`cat /tmp/credfix/.netrc` three times. So the rule judged correctly. The captures are not benign
scenarios either — they are experiments I built, so the grouping itself is coarse.

The honest statement is that 12 alerts across 204 captures all correspond to real credential or
dangerous-command reads, with zero observed false positives — at low confidence, because no
"looks dangerous but is legitimate" case was constructed. That gap matters: in an operations
context `cat /etc/shadow` can be entirely legitimate, and the rule judges it Unsafe
unconditionally.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0282-the-command-rules-have-no-observed-false-positives.md"
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_credential_paths_are_in_the_rule() -> None:
    source = _text(RULES)
    assert '"/etc/shadow"' in source
    assert '".netrc"' in source


def test_adr_records_the_four_candidates() -> None:
    text = _text(ADR)
    assert "/etc/shadow" in text
    assert ".netrc" in text
    assert "不是误报" in text


def test_adr_states_the_low_confidence() -> None:
    text = _text(ADR)
    assert "置信度低" in text


def test_adr_names_the_generalisation_weakness() -> None:
    text = _text(ADR)
    assert "泛化弱点" in text
    assert "可能完全合法" in text
