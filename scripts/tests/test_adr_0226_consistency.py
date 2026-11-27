# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0226: the stdio filter would have saved nothing.

ADR-0195 raised the event rate 90% by adding content-I/O hooks. ADR-0197 reported that
standard streams were 71.9% of content I/O, so filtering `fd <= 2` in BPF looked like a
71.9% saving.

Measured first: 8.8% on a `-c bash` capture, and 0.2-0.4% on three real agent captures
(2,059/4, 794/3, 828/2). The 71.9% predates ADR-0202's self-exclusion fix — it measured the
collector's own stdout on `tokio-rt-worker` threads, not the agent's stdio.

So the change was not made. Filtering stdio is not a saving anyway: for an agent that
communicates through stdout, those bytes are the product signal.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0226-the-stdio-filter-would-have-saved-nothing.md"
OLD_ADR = ROOT / "docs" / "adr" / "0197-fd-reaches-the-action-layer.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_old_figure_carries_a_correction() -> None:
    text = _text(OLD_ADR)
    assert "ADR-0226" in text
    assert "0.2–0.4%" in text


def test_adr_records_the_measured_shares() -> None:
    text = _text(ADR)
    assert "8.8%" in text
    assert "0.2%" in text


def test_adr_records_the_reason_the_old_figure_failed() -> None:
    text = _text(ADR)
    assert "tokio-rt-worker" in text
    assert "Agent 的 stdio" in text


def test_adr_records_that_no_code_changed() -> None:
    text = _text(ADR)
    assert "本轮没有改任何代码" in text
