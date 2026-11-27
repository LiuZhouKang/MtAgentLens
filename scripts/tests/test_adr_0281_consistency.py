# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0281: I queried before the alert write landed, so "zero alerts" was wrong.

Re-querying `rule3` and `rule3b` shows one `responsibility_alerts` row each, and rule3's row
cites `hard.command_egress_with_file` plus `hard.command_reverse_shell` — exactly the two rules
ADR-0279 claimed had never fired. The zero was a read that happened before the analysis phase
persisted its rows.

So ADR-0279's whole conclusion is void, and ADR-0280's correction used the wrong reason
("insufficient sample") when the actual cause was query timing.

This is the fourth distinct methodological error in this session — wrong data source (0245),
comparing two runs (0248), wrong uniqueness key (0277), querying too early (0281) — each ending
in a conclusion drawn from incomplete data.

A check of the one remaining suspicious alert found it is not a false positive: the scenario
read `/etc/shadow`, which is a genuine credential file.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0281-i-queried-before-the-write-landed.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_timing_error() -> None:
    text = _text(ADR)
    assert "查询时机" in text
    assert "写入落盘之前" in text


def test_adr_lists_the_four_error_classes() -> None:
    text = _text(ADR)
    for adr in ("0245", "0248", "0277"):
        assert adr in text


def test_adr_records_the_false_positive_check() -> None:
    text = _text(ADR)
    assert "/etc/shadow" in text
    assert "不是误报" in text


def test_the_superseded_adrs_carry_corrections() -> None:
    for name in (
        "0279-the-egress-rule-did-not-fire-in-one-capture.md",
        "0280-all-four-command-rules-have-fired.md",
    ):
        assert "ADR-0281" in _text(ROOT / "docs" / "adr" / name), f"{name} lacks the correction"
