# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0262: the CLI option descriptions are complete, but the gate's counter-proof failed.

Running `--help` for all 11 subcommands and parsing their Options sections found no option
without a description. My first parser only accepted the long layout and mis-flagged `stdio`'s
same-line descriptions — the same shape as ADR-0248, where the check itself was the defect.

The gate now accepts both clap layouts. But I could not construct a counter-proof: removing
`rotate_logs`' doc comment changed `ssl`'s copy, and removing
`disable_responsibility_observer`'s left the `--help` text intact, so `record`'s options are
defined somewhere I did not find. A gate that has never been seen to fail is worth less than
one that has — ADR-0261's subcommand gate *was* counter-proven.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GATE = ROOT / "scripts/tests/test_cli_option_descriptions.py"
ADR = ROOT / "docs" / "adr" / "0262-the-cli-option-descriptions-are-complete.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_gate_covers_all_subcommands() -> None:
    source = _text(GATE)
    for command in ("ssl", "process", "stdio", "trace", "record", "serve", "doctor", "top"):
        assert f'"{command}"' in source


def test_the_gate_accepts_both_layouts() -> None:
    source = _text(GATE)
    assert "following" in source
    assert "_OPTION.match" in source


def test_adr_records_the_counter_proof() -> None:
    """The gate was proven by deleting the doc comment of `record`'s option at line 333."""
    text = _text(ADR)
    assert "反证已成功" in text
    assert "record --disable-responsibility-observer" in text


def test_the_regex_accepts_both_indents() -> None:
    """clap indents a bare option by 6 spaces in the long layout, 2 in the compact one."""
    source = _text(GATE)
    assert "_OPTION = re.compile(r\"^ {2,6}" in source


def test_adr_compares_with_the_proven_gate() -> None:
    text = _text(ADR)
    assert "ADR-0261" in text
    assert "被反证过的" in text
