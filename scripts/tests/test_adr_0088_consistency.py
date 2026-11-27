# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0088: root-cause chains are built on `/proc` reads.

ADR-0087 retracted the 81.6% because the roots were `/proc` nodes. Fixing the
exporter (all resource variants render, chains carry labels) revealed the deeper
problem: 99.2% of chains contain `/proc` or `/sys` nodes.

ADR-0063 excluded pseudo-filesystems from *policy boundaries*, but the PBC edge is
still created and the claim still exists — only its classification changed
(ADR-0064). The verdict layer was fixed; the claim layer was not.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0088-root-cause-chains-are-built-on-proc.md"
MAIN = ROOT / "collector/src/main.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_every_resource_variant_renders() -> None:
    source = _text(MAIN)
    start = source.index("fn resource_label(")
    body = source[start : start + 1600]
    for variant in (
        "File",
        "Network",
        "Process",
        "LlmConversation",
        "ToolCall",
        "Credential",
        "Context",
    ):
        assert variant in body, f"{variant} must render a label"


def test_chains_carry_labels_not_just_kinds() -> None:
    source = _text(MAIN)
    start = source.index("let chain: Vec<String>")
    body = source[start : start + 1200]
    assert "resource_label(resource)" in body


def test_adr_records_the_99_percent() -> None:
    text = _text(ADR)
    assert "99.2%" in text
    assert "130" in text


def test_adr_identifies_the_incomplete_adr_0063_fix() -> None:
    text = _text(ADR)
    assert "只修了一半" in text
    assert "claim 层没修" in text


def test_adr_states_that_the_fix_belongs_in_the_claim_layer() -> None:
    """Filtering at root selection would hide the symptom, not fix it."""
    text = _text(ADR)
    assert "不该产生" in text
    assert "掩盖症状" in text


def test_adr_states_what_was_not_verified() -> None:
    text = _text(ADR)
    assert "未验证" in text
    assert "未知" in text
