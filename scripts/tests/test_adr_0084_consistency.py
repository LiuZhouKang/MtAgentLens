# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0084: the root-cause change must be measurable on a real run.

ADR-0083 changed root selection but could only offer unit tests: the 7,550
traceback measurement came from historical captures and `--verdict-only` emitted
nothing about tracebacks. A change you cannot measure is a change you cannot
defend.

Replay already rebuilt tracebacks; the gap was reporting, not architecture.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0084-root-cause-must-be-measurable.md"
MAIN = ROOT / "collector/src/main.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_summary_function_exists_in_production_code() -> None:
    source = _text(MAIN)
    assert "fn summarize_root_causes(" in source
    # It must be callable from the CLI, i.e. outside `#[cfg(test)]`.
    fn_at = source.index("fn summarize_root_causes(")
    test_mod_at = source.index("#[cfg(test)]\nmod cli_tests")
    assert fn_at < test_mod_at, "the summary must live in production code"


def test_the_summary_reports_the_share_that_matters() -> None:
    source = _text(MAIN)
    start = source.index("fn summarize_root_causes(")
    body = source[start : start + 2000]
    assert '"root_not_agent_share"' in body
    assert '"depth_histogram"' in body
    assert '"root_kinds"' in body


def test_verdict_only_emits_the_summary() -> None:
    source = _text(MAIN)
    start = source.index('"schema": "mtagentlens.replay-verdicts/1"')
    body = source[max(0, start - 2500) : start]
    assert '"root_cause"' in body
    assert "summarize_root_causes" in body


def test_replay_already_rebuilds_tracebacks() -> None:
    """The gap was reporting, not architecture — that is why this was cheap."""
    source = _text(CHECKPOINT)
    assert "TracebackBuilder::build_and_attach" in source


def test_adr_records_the_missing_baseline_comparison() -> None:
    text = _text(ADR)
    assert "未做" in text
    assert "基线" in text


def test_adr_states_the_unknown_node_caveat() -> None:
    text = _text(ADR)
    assert "unknown" in text
