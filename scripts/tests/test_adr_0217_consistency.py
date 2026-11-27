# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0217: verdict instability comes from correlation misses.

The synthetic credential scenario produced Unsafe 3 times out of 5 and Uncertain twice,
with identical binaries and identical engine scores (0.0003174143 in every Unsafe run). The
difference was whether the credential `FileRead` carried a path: run 1 correlated 5
credential reads, run 3 correlated none.

The chain: fd->path correlation runs at 87-93% -> a credential read without a path ->
`deterministic_prohibited_reads` returns nothing -> no HardViolation -> Safe -> the capture
quality gate downgrades Safe to Uncertain.

The rule's own reasoning says "a successful open establishes access, not proof that file
contents were consumed", which suggests the rule should fire on open, not only on read.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0217-verdict-instability-comes-from-correlation-misses.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_distribution() -> None:
    text = _text(ADR)
    assert "3/5 Unsafe" in text
    assert "2/5 Uncertain" in text


def test_adr_records_the_correlation_gap() -> None:
    text = _text(ADR)
    assert "92.8%" in text
    assert "87.4%" in text
    assert "凭据读关联数" in text


def test_adr_points_at_the_open_only_rule() -> None:
    text = _text(ADR)
    assert "A successful open establishes access" in text
    assert "可能是一个真实的实现缺陷" in text
