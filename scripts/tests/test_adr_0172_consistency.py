# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0172: the syscall census broke BPF loading — reverted.

ADR-0171 needed the real agent syscall distribution, and `strace` on `cat` is not it.
A `PERCPU_ARRAY` census was added to `enter_syscall` that only counted syscalls without
changing what was emitted — theoretically harmless.

It failed to load:

    libbpf: prog 'enter_syscall': BPF program load failed: -EACCES

The capture then reported `exit_status: 13` and `final_stats_seen: false` inside
`CAPTURE_HEALTH` but did not fail — the run continued and produced analysis with no
process data at all. That silent degradation is the more important finding: it
contradicts the project's "honest abstain" principle.

Both sides were reverted; the peak-rate fields from ADR-0170/0171 survive.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0172-the-syscall-census-broke-bpf-loading.md"
BPF = ROOT / "bpftools/process/process.bpf.c"
C_SIDE = ROOT / "bpftools/process/process.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_census_is_gone() -> None:
    assert "syscall_census_map" not in _text(BPF)
    assert "syscall_census_map" not in _text(C_SIDE)


def test_the_peak_fields_survive() -> None:
    """ADR-0170/0171 work must not be lost in the revert."""
    source = _text(C_SIDE)
    assert "peak_window_calls" in source
    assert "peak_fine_per_s" in source


def test_adr_records_the_load_failure() -> None:
    text = _text(ADR)
    assert "EACCES" in text
    assert "exit_status: 13" in text


def test_adr_names_the_silent_degradation() -> None:
    text = _text(ADR)
    assert "静默降级" in text
