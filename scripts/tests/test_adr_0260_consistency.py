# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0260: two CLI commands had swapped descriptions.

`mtagentlens --help` showed `serve` described as "Check that this host can run MtAgentLens
(kernel, privileges, probes, agents)" and `doctor` with no description at all — a copy-paste
that put doctor's job on serve and left doctor blank. A user reading that would expect `serve`
to self-check (it starts a server) and would not know what `doctor` does, even though doctor is
the command to run before deploying.

The doc comments are corrected: `serve` keeps only its own line, and `doctor` gains a
description of what it checks.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MAIN = ROOT / "collector/src/main.rs"
ADR = ROOT / "docs" / "adr" / "0260-two-cli-commands-had-swapped-descriptions.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_serve_no_longer_claims_to_be_doctor() -> None:
    source = _text(MAIN)
    start = source.index("    Serve {")
    # Look back over the doc comment block that precedes the variant.
    block = source[max(0, start - 500) : start]
    assert "Check that this host can run" not in block
    assert "Read-only web server over existing runs" in block


def test_doctor_has_a_description() -> None:
    source = _text(MAIN)
    start = source.index("    Doctor {")
    block = source[max(0, start - 400) : start]
    assert "Check that this host can run MtAgentLens" in block


def test_adr_records_the_swap() -> None:
    text = _text(ADR)
    assert "复制粘贴" in text
    assert "doctor` 完全没有描述" in text or "完全没有描述" in text
