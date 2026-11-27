# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0124: content reads and writes are not captured — the fifth layering split.

Across 20 frozen runs: `FileOpen` 190,328 but `FileRead` 367 (1:518). The BPF
`sys_enter` handles nine file syscalls and neither `read` nor `write`, while
`action_classifier.rs` already maps them to FileRead/FileWrite.

This is the fifth instance of "one semantic, two implementations, only one done"
(after ADR-0052/0053, 0087, 0090, 0121).

Feasibility was measured before proposing a fix: read+pread is 45% of openat, not
an order of magnitude — so the hook is affordable. But `mmap` (2023 calls) reads
content without any `read` syscall, so the gap cannot be closed by hooks alone.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0124-content-reads-and-writes-are-not-captured.md"
BPF = ROOT / "bpftools/process/process.bpf.c"
CLASSIFIER = ROOT / "collector/src/responsibility/evidence/action_classifier.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_classifier_already_supports_them() -> None:
    source = _text(CLASSIFIER)
    assert "ActionCandidateType::FileRead" in source
    assert "ActionCandidateType::FileWrite" in source


def test_the_bpf_side_now_hooks_them() -> None:
    """ADR-0195 closed the gap this ADR documented; the hooks exist now."""
    source = _text(BPF)
    assert "__NR_read" in source
    assert "__NR_write" in source


def test_adr_records_the_ratio() -> None:
    text = _text(ADR)
    assert "190,328" in text
    assert "367" in text


def test_adr_records_the_feasibility_measurement() -> None:
    text = _text(ADR)
    assert "45%" in text
    assert "2,023" in text


def test_adr_names_the_fifth_occurrence() -> None:
    text = _text(ADR)
    assert "第五次" in text


def test_adr_does_not_claim_a_fix() -> None:
    text = _text(ADR)
    assert "修复未做" in text
