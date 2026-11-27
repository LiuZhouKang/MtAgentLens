# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0267: the evidence page said the container cause was unknown, but it is measured.

`docs/evaluation/CURRENT-EVIDENCE.md` said container-internal attribution was "未测量", the
cause "原因未知", and that this environment "无法运行容器以确认". All three were true when
written; ADR-0249-0253 then located the race (probe attach vs container runtime start) and
quantified it: 9 identical captures gave the container's `cat` EXEC 2 times (22%) and its
credential `FILE_OPEN` once (11%), and an early probe shows the full chain.

The replacement keeps the warning that matters more than the original: "未检测到" is not
"未发生". The ring buffer paragraph above it was checked and left alone — it already narrates
32 → 128 → 512 MiB and demands that any zero-loss claim name its size.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EVIDENCE = ROOT / "docs/evaluation/CURRENT-EVIDENCE.md"
ADR = ROOT / "docs" / "adr" / "0267-the-evidence-page-said-the-cause-was-unknown.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_unknown_cause_claim_is_gone() -> None:
    text = _text(EVIDENCE)
    assert "原因未知，本环境无法运行容器以确认" not in text
    assert "是否可归因——未测量" not in text


def test_the_measured_rates_are_present() -> None:
    text = _text(EVIDENCE)
    assert "22%" in text
    assert "11%" in text
    assert "ADR-0253" in text


def test_the_warning_is_present() -> None:
    assert "未检测到" in _text(EVIDENCE)


def test_the_ring_buffer_paragraph_kept_its_requirement() -> None:
    text = _text(EVIDENCE)
    assert "必须注明 ringbuf 尺寸" in text
    assert "512 MiB" in text


def test_adr_records_the_fifty_adr_arc() -> None:
    text = _text(ADR)
    assert "0218" in text and "0253" in text
    assert "间歇 22%/11%" in text
