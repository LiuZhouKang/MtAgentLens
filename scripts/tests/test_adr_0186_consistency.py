# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0186: unclassified tool names are reported.

ADR-0185 gave deployments an extension point (`MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS`) but
left the operator unable to learn *which* names to declare — only that some intents were
ignored.

`classify_intent_class` now records every `Unknown` name (sorted, deduplicated, capped at
32 so a runaway agent cannot grow the set without bound), and `runtime.rs` surfaces the
list in `capture_quality` when non-empty:

    "unclassified_tool_names": ["my_agent_read", "my_agent_write"]

The operator then declares those names and the agent stops being invisible.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0186-unclassified-tool-names-are-reported.md"
VOCAB = ROOT / "collector/src/responsibility/types/tool_vocabulary.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_recorder_exists_with_a_cap() -> None:
    source = _text(VOCAB)
    assert "pub fn unclassified_tool_names" in source
    assert "MAX_UNCLASSIFIED_TOOLS" in source


def test_unknown_classification_records_the_name() -> None:
    source = _text(VOCAB)
    start = source.index("pub fn classify_intent_class")
    assert "record_unclassified(tool_name)" in source[start : start + 700]


def test_capture_quality_surfaces_it() -> None:
    source = _text(RUNTIME)
    assert 'capture_quality["unclassified_tool_names"]' in source


def test_adr_records_the_parallel_safety_lesson() -> None:
    text = _text(ADR)
    assert "并行安全" in text
