# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0141: ContentIngress is never produced in production code.

ADR-0139 concluded WAM needs MCP traffic. ADR-0140 §8 raised a narrower question: R2
does not need an authority snapshot, so could it fire without MCP?

Partially refuted, and worse: `native_tool_call` exists (4 of 5 intents, format
`OpenAi`), so the Proposal layer could work — but `content_ingress_from_event` is
**only called from its own test**. Production never emits a ContentIngress fact, so
`links_witnessed` can never be satisfied and `edges` stays 0.

That is a wiring omission, not a design decision: the adapter function is written,
documented and tested.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0141-content-ingress-is-never-produced-in-production.md"
COLLECTOR = ROOT / "collector/src"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_producer_is_only_called_from_its_own_test() -> None:
    """Guard the gap: if production wiring is added, this test must change."""
    call_sites: list[str] = []
    for path in COLLECTOR.rglob("*.rs"):
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if "content_ingress_from_event(" in line and "pub fn" not in line:
                call_sites.append(f"{path.relative_to(ROOT)}:{number}")
    assert len(call_sites) == 1, (
        "expected exactly one call site (the adapter's own test), found: "
        + ", ".join(call_sites)
    )
    assert "collector_adapter.rs" in call_sites[0]


def test_adr_records_the_partial_refutation() -> None:
    text = _text(ADR)
    assert "native_tool_call" in text
    assert "4/5" in text


def test_adr_frames_it_as_wiring_not_design() -> None:
    text = _text(ADR)
    assert "接线遗漏" in text
    assert "不是有意省略" in text


def test_adr_names_the_blocker_before_fixing() -> None:
    """claim_key has no obvious source in the event path."""
    text = _text(ADR)
    assert "claim_key" in text
    assert "在查清" in text
