# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0179: the ringbuf size is an evidence boundary.

ADR-0168 enlarged the ringbuf from 32 MiB to 128 MiB, which changed the drop rate that
every capture-dependent experiment relies on. Any claim of "zero drops" or "complete
capture" must therefore state which configuration produced it.

`docs/evaluation/CURRENT-EVIDENCE.md` gained that statement in its "version and evidence
boundary" section — deliberately not in "experiment status", because no experiment was
re-run, and implying otherwise would be a false claim.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0179-the-ringbuf-size-is-an-evidence-boundary.md"
EVIDENCE = ROOT / "docs/evaluation/CURRENT-EVIDENCE.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_boundary_is_recorded() -> None:
    source = _text(EVIDENCE)
    assert "128 MiB" in source
    assert "32 MiB" in source
    assert "必须注明" in source


def test_the_drop_numbers_are_recorded() -> None:
    source = _text(EVIDENCE)
    assert "4/5" in source
    assert "10/10" in source


def test_the_peak_caveat_is_recorded() -> None:
    source = _text(EVIDENCE)
    assert "78,360" in source


def test_adr_explains_the_section_choice() -> None:
    text = _text(ADR)
    assert "放错章节" in text
    assert "虚假声明" in text
