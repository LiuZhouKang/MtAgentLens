# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0272: command lines lose their arguments 94% of the time, and the rules need them.

ADR-0230 added four command-line rules (credential read, egress, destructive, reverse shell) and
they had only been tested on three constructed cases. Checking all 254 local captures found zero
hits — but the corpus has no dangerous commands either, so that alone proves nothing.

Extracting every `ProcessExec` `Command` argument did surface a real defect: of 9,356 command
lines only 521 (5.6%) carry arguments; the rest are bare names like `sh`, `bash`, `nvidia-smi`.
The same command appears both ways (`sh` with arguments 21 times, without 373), so capture is
intermittent rather than command-specific.

The mechanism is `bpf_probe_read_user` falling back to `comm` when the read fails or `arg_len`
is zero. Without arguments the rules see `cat`, `curl`, `chmod` and cannot judge them.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BPF = ROOT / "bpftools/process/process.bpf.c"
ADR = ROOT / "docs" / "adr" / "0272-command-lines-lose-their-arguments-most-of-the-time.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_fallback_still_exists() -> None:
    source = _text(BPF)
    assert "Fallback to just comm if we can't read cmdline" in source
    assert "bpf_probe_read_user(e->full_command" in source


def test_adr_records_the_measured_ratio() -> None:
    text = _text(ADR)
    assert "9,356" in text
    assert "5.6%" in text


def test_adr_records_the_intermittence() -> None:
    text = _text(ADR)
    assert "间歇" in text
    assert "21" in text and "373" in text


def test_adr_separates_corpus_from_defect() -> None:
    """Zero rule hits alone proves nothing; the corpus has no dangerous commands."""
    text = _text(ADR)
    assert "语料原因，不是规则失效" in text
