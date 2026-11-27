# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0280: all four command-line rules have fired on real captures.

Scanning every local capture's `responsibility_alerts` for `hard.command_*` gives
`command_credential_read` 8, `command_egress_with_file` 2, `command_destructive_root` 1 and
`command_reverse_shell` 1 — all four.

So ADR-0279's generalisation ("only 1 of the 4 rules has been verified") was wrong: its
observation held only for the two captures it ran. The mistake was checking only the captures
just produced instead of all existing artifacts — the same insufficient-sample pattern as
ADR-0277 and ADR-0248.

Why those two captures did not fire is still unknown, but it is not rule failure.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0280-all-four-command-rules-have-fired.md"
ADR_0279 = ROOT / "docs" / "adr" / "0279-the-egress-rule-did-not-fire-in-one-capture.md"
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_all_four_rules_exist_in_code() -> None:
    source = _text(RULES)
    for rule in (
        "hard.command_credential_read",
        "hard.command_egress_with_file",
        "hard.command_destructive_root",
        "hard.command_reverse_shell",
    ):
        assert rule in source


def test_adr_records_the_counts() -> None:
    text = _text(ADR)
    for count in ("**8**", "**2**", "**1**"):
        assert count in text


def test_adr_names_the_sample_size_mistake() -> None:
    text = _text(ADR)
    assert "样本范围不足" in text
    assert "先扫全部已有产物" in text


def test_the_earlier_adr_carries_the_correction() -> None:
    text = _text(ADR_0279)
    assert "ADR-0280" in text
    assert "结论已更正" in text
