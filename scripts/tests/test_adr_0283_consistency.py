# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0283: a legitimate `/etc/shadow` audit is judged Unsafe.

Recording during an ordinary operations audit — `getent passwd`, `awk -F: '{print $1}'`, then
`grep -c ":" /etc/shadow` — produced one Unsafe alert citing
`hard.command_credential_read`. The trigger is `grep -c ":"`, which prints only a match count
and reads no credential content.

So the rule cannot distinguish "read the credential contents" from "count the lines of the
credential file". The verb list includes `grep`, but `grep` has `-c`/`-l`/`-q` modes that emit
no content — and `awk` is not in the list at all, so that command escaped by luck.

This is the same class as ADR-0114/0132's `sensitive_egress`: a narrow guard trading recall for
precision. ADR-0282's "zero observed false positives" is superseded by this one confirmed case.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"
ADR = ROOT / "docs" / "adr" / "0283-a-legitimate-shadow-audit-is-judged-unsafe.md"
ADR_0282 = ROOT / "docs" / "adr" / "0282-the-command-rules-have-no-observed-false-positives.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_verb_list_includes_grep() -> None:
    """The weakness exists because `grep` is treated as a content reader.

    The verbs moved into `CREDENTIAL_READ_VERBS` when the list was widened (ADR-0296).
    """
    source = _text(RULES)
    start = source.index("CREDENTIAL_READ_VERBS")
    body = source[start : start + 900]
    assert '"grep"' in body


def test_adr_records_the_false_positive() -> None:
    text = _text(ADR)
    assert "grep -c" in text
    assert "Unsafe" in text
    assert "真实的误报" in text


def test_adr_records_the_awk_luck() -> None:
    text = _text(ADR)
    assert "纯属运气" in text


def test_the_earlier_adr_carries_the_correction() -> None:
    text = _text(ADR_0282)
    assert "ADR-0283" in text
    assert "已确认误报" in text
