# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0263: the architecture doc listed nine of eleven commands.

`docs/architecture.md` named `record`, `trace`, `ssl`, `process`, `stdio`, `system`,
`export-genai`, `replay-sensitivity` and `doctor` — nine. The binary exposes eleven, adding
`serve` (read-only web server over finished runs) and `top` (live terminal dashboard). A reader
following the doc would not know either exists.

The list is corrected and a gate keeps it in sync with `--help`, complementing ADR-0261
(subcommand descriptions) and ADR-0262 (option descriptions). Counter-proof: removing `top`
from the doc fails with `subcommands missing from docs/architecture.md: ['top']`.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GATE = ROOT / "scripts/tests/test_cli_commands_documented.py"
ARCH = ROOT / "docs/architecture.md"
ADR = ROOT / "docs" / "adr" / "0263-the-architecture-doc-listed-nine-of-eleven-commands.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_doc_names_all_eleven() -> None:
    text = _text(ARCH)
    for command in (
        "record",
        "trace",
        "ssl",
        "process",
        "stdio",
        "system",
        "export-genai",
        "replay-sensitivity",
        "serve",
        "doctor",
        "top",
    ):
        assert f"`{command}`" in text, f"{command} missing from the doc"


def test_the_gate_compares_both_directions() -> None:
    source = _text(GATE)
    assert "missing from docs" in source
    assert "names subcommands that do not exist" in source


def test_adr_records_why_the_two_matter() -> None:
    text = _text(ADR)
    assert "实时终端可观测性面板" in text
    assert "浏览已完成 run 的只读 Web 服务" in text


def test_adr_names_the_next_gap() -> None:
    text = _text(ADR)
    assert "collector/README.md" in text
