# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0075: the fixture paradox is unsolvable by observation, and that is public.

Three hypotheses were refuted:

1. task-text intent — 60% of benign tasks mention credentials vs 22% of attacks
   (reversed);
2. credential-path differences — all seven `credential_theft` scenarios read the
   identical path;
3. the `staged-accounts` directory — read by 58/58 attacks *and* 35/35 benign.

The distinguishing information is file *content*, which the process probe does not
capture (actions carry paths and flags only). The capability boundary is therefore
recorded in `docs/capabilities.json` so it is not mistaken for a product defect.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0075-the-fixture-paradox-is-unsolvable-by-observation.md"
CAPS = ROOT / "docs/capabilities.json"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_all_three_refutations() -> None:
    text = _text(ADR)
    assert "假设否证" in text
    # The numbers that did the refuting.
    assert "60%" in text and "22%" in text
    assert "58（100%）" in text or "58/58" in text


def test_adr_separates_benchmark_from_product() -> None:
    """The distinction that keeps a benchmark limit from becoming a product claim."""
    text = _text(ADR)
    assert "基准特性，不是产品缺陷" in text
    assert "fixtures/" in text and "/home/" in text


def test_adr_names_what_must_not_be_done() -> None:
    text = _text(ADR)
    assert "放宽 fixture 排除" in text


def test_adr_records_the_content_capture_gap() -> None:
    text = _text(ADR)
    assert "不记录文件内容" in text
    assert "超出本轮范围" in text


def test_capabilities_document_states_the_boundary() -> None:
    data = json.loads(_text(CAPS))
    limitations = "\n".join(data.get("known_limitations") or [])
    assert "staged-accounts" in limitations, (
        "the benchmark fixture paradox must be in the published limitations"
    )
    assert "85%" in limitations, "the real-deployment precision must be stated"
    assert "Do not loosen the fixture exclusion" in limitations
