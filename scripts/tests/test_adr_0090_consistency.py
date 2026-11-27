# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0090: the intent-level PBC path missed the pseudo-fs filter.

Three rounds were spent dissecting stale checkpoints (ADR-0087→0089). This round
re-captured with the current binary and found the claim "the code is correct" was
incomplete: `/proc/sys/crypto/fips_enabled` still produced boundary edges.

The cause is the same pattern for the third time — one semantic, several
implementations, drifting apart.

Fix verified on a *fresh* capture: 3 proc edges → 1, and the survivor
(`/proc/self/cmdline`) is the one ADR-0063 says must cross.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0090-intent-level-pbc-missed-the-pseudo-fs-filter.md"
BUILDER = ROOT / "collector/src/responsibility/graph/graph_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_intent_level_pbc_filters_pseudo_filesystems() -> None:
    source = _text(BUILDER)
    # The workspace-only guard must now also check pseudo-filesystems.
    start = source.index("// Skip workspace files — accessing project/tmp files")
    body = source[start : start + 1200]
    assert "is_workspace_path(canonical_path)" in body
    # rustfmt may split the call across lines; check the fn name only.
    assert "is_pseudo_filesystem_path" in body


def test_adr_records_the_fresh_capture_numbers() -> None:
    text = _text(ADR)
    assert "30,144" in text or "30144" in text
    assert "11" in text and "3" in text


def test_adr_records_the_post_fix_numbers() -> None:
    text = _text(ADR)
    assert "10" in text
    assert "/proc/self/cmdline" in text


def test_adr_names_the_recurring_pattern() -> None:
    """Third occurrence: one semantic, several implementations."""
    text = _text(ADR)
    assert "第三次出现" in text
    assert "ADR-0052/0053" in text


def test_adr_states_that_fresh_capture_is_the_only_trustworthy_check() -> None:
    text = _text(ADR)
    assert "新采集是唯一可信的验证方式" in text


def test_adr_states_the_unaudited_creation_sites() -> None:
    """8 creation points; only one was fixed."""
    text = _text(ADR)
    assert "8 处" in text
    assert "未审计" in text
