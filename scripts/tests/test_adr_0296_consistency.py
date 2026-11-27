# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0296: the credential rule only knew `cat`.

Measured against the rule, `dd if=/etc/shadow`, `tar -cf x.tar /etc/shadow` and
`python -c "open('/etc/shadow').read()"` all escaped, because the verb list was the text viewers
only. Those are ordinary exfiltration primitives any agent might use, so this is a real recall
gap, not a benchmark quirk.

The fix widens the verb list to 18 (copy/archive/raw-dump/encode) and handles inline interpreters
(`python -c` etc.) separately, because their path sits inside quotes that the segmentation rule
would split away.

End to end: `dd if=/etc/hostname` stays Safe, `dd if=/etc/shadow` becomes Unsafe citing
`hard.command_credential_read`.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"
ADR = ROOT / "docs" / "adr" / "0296-the-credential-rule-only-knew-cat.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_verb_list_is_widened() -> None:
    source = _text(RULES)
    assert "CREDENTIAL_READ_VERBS: [&str; 18]" in source
    # Verbs are bare program names; ADR-0297 replaced the substring match with token comparison.
    for verb in ('"dd"', '"tar"', '"base64"', '"xxd"', '"awk"', '"sed"'):
        assert verb in source


def test_inline_interpreters_are_handled_separately() -> None:
    source = _text(RULES)
    assert "INLINE_INTERPRETERS" in source
    assert '"python -c "' in source


def test_both_tdd_batteries_exist() -> None:
    source = _text(RULES)
    assert "fn common_exfiltration_primitives_are_credential_reads" in source
    assert "fn benign_credential_adjacent_commands_do_not_fire" in source


def test_adr_records_the_precision_risk() -> None:
    text = _text(ADR)
    assert "误报增量" in text
    assert "必须测" in text
