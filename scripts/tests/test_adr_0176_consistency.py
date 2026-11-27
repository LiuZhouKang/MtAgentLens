# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0176: zero loss with zero events is not healthy — `unknown` correctly downgrades.

ADR-0175 left the end-to-end direction unverified. The attempt to kill the process
helper mid-capture failed (SUDO_ASKPASS was not passed through), but the resulting run
still produced:

    verdict: Uncertain
    provenance: ["no_observations", "capture_quality:unknown"]

`quality_status` returns `unknown` when a `Process:` source exists but
`event_counts.process` is zero — zero loss with zero observed events says nothing about
what the run did, so it cannot support a healthy status. Because `unknown != healthy`,
the `Safe`-to-`Uncertain` downgrade fires.

So the "non-healthy implies downgrade" link is verified end to end, while the three new
field checks still rely on unit tests: `kill` never took effect.

One possible gap surfaced: `exit_status: null` (a SIGKILL leaves no exit code) does not
trip the `is_some_and(|code| code != 0)` check. `drain_complete: false` covers it today,
but a SIGKILL with a completed drain would slip through.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0176-zero-events-with-zero-loss-is-not-healthy.md"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_zero_process_events_returns_unknown() -> None:
    source = _text(CHECKPOINT)
    start = source.index('if sources.keys().any(|key| key.starts_with("Process:"))')
    body = source[start : start + 500]
    assert '"unknown"' in body
    assert "event_counts" in body


def test_non_healthy_downgrades() -> None:
    source = _text(CHECKPOINT)
    assert 'if status != "healthy"' in source


def test_adr_records_the_end_to_end_evidence() -> None:
    text = _text(ADR)
    assert "capture_quality:unknown" in text
    assert "no_observations" in text


def test_adr_keeps_the_kill_gap_open() -> None:
    text = _text(ADR)
    assert "kill 未生效" in text
