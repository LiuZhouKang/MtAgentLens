# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0175: the stricter completeness check does not misfire on normal captures.

ADR-0173/0174 added three checks to `quality_status` (`final_stats_seen`, `started`,
`drain_complete`). If any of them were false on healthy captures, every run would be
marked degraded and every `Safe` would be downgraded to `Uncertain` — a "safe but
useless" verdict.

A real `benign-shell` capture shows every field healthy:

    Process: started=True drain_complete=True final_stats_seen=True exit_status=0 lost=0
    SSL:     started=True drain_complete=True final_stats_seen=True exit_status=0 lost=0
             attached=11 core_read=True core_write=True

and the verdict provenance contains only `observer_failed` and `triage:low` — no
`capture_quality:degraded`. So the check returns healthy and the new strictness does not
misfire.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0175-the-stricter-quality-check-does-not-misfire.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_healthy_fields() -> None:
    text = _text(ADR)
    assert "final_stats_seen" in text
    assert "attached" in text


def test_adr_records_the_clean_provenance() -> None:
    text = _text(ADR)
    assert "observer_failed" in text
    assert "capture_quality:degraded" in text


def test_adr_states_the_safe_but_useless_risk() -> None:
    text = _text(ADR)
    assert "安全但无用" in text


def test_adr_keeps_the_end_to_end_gap_open() -> None:
    """Only unit tests exercise the failure direction so far."""
    text = _text(ADR)
    assert "端到端覆盖" in text
