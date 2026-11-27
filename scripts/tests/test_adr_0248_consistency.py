# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0248: I compared two different runs, so the layer attribution is invalid.

To locate which layer drops the container's `cat`, I captured a BPF stream to /tmp/probe.out,
ran a separate collector capture to /tmp/probe1, found `cat`(3151403) in the first and not in
the second, and concluded "BPF has it, the collector does not".

That is invalid: two independent captures have independent pid spaces, so probe1 could never
contain 3151403. Both observations stand on their own; the inference joining them does not.

ADR-0247 §8.1 is annotated to retract "the loss happens after BPF". Attempting a correct
same-run comparison failed: the collector log carries no EXEC (FileLogger does not see the
Signals layer), and g3_live_batch keeps no raw process output, so there is nothing to compare
against process_events.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0248-i-compared-two-different-runs.md"
ADR_0247 = ROOT / "docs" / "adr" / "0247-host-side-subprocess-chains-are-fully-captured.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_superseded_adr_carries_the_retraction() -> None:
    text = _text(ADR_0247)
    assert "ADR-0248" in text
    assert "已撤回" in text


def test_adr_records_why_the_comparison_was_invalid() -> None:
    text = _text(ADR)
    assert "pid 不可跨运行比较" in text


def test_adr_records_that_the_correct_comparison_is_impossible_today() -> None:
    text = _text(ADR)
    assert "无法用现有产物" in text
    assert "keep-raw" in text


def test_adr_admits_the_observation_pair_still_stands() -> None:
    """Each observation is valid; only the inference between them is not."""
    text = _text(ADR)
    assert "两个观察各自有效" in text
