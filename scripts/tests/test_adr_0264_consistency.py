# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0264: the observability matrix had a stale HTTP/2 item and no container figure.

Section 9 of `docs/research/agent-observability-matrix.md` claimed "agtap only reassembles
HTTP/1.1" — false since ADR-0024, which validates 144/144 requests and 140/140 responses over
real captures. It is the same stale claim ADR-0188 fixed in `capabilities.json` entry 1 and
ADR-0210 fixed in entry 18; this is the third document, found only now.

The section also gained the container figure: 9 identical captures gave the container's `cat`
EXEC 2 times (22%) and its credential `FILE_OPEN` once (11%), because the probe's attach races
the container runtime. A host-only agent is covered near 100%, so a hit rate must be stated
per deployment shape.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MATRIX = ROOT / "docs/research/agent-observability-matrix.md"
ADR = ROOT / "docs" / "adr" / "0264-the-observability-matrix-had-a-stale-http2-item.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_stale_claim_is_gone() -> None:
    text = _text(MATRIX)
    assert "agtap 只重组 HTTP/1.1；主流 provider" not in text


def test_the_http2_capability_is_recorded() -> None:
    text = _text(MATRIX)
    assert "144/144" in text
    assert "ADR-0024" in text


def test_the_container_figure_is_recorded() -> None:
    text = _text(MATRIX)
    assert "11%" in text
    assert "ADR-0253" in text


def test_adr_records_the_third_occurrence() -> None:
    text = _text(ADR)
    assert "第三处" in text
    assert "修一处不搜同类" in text
