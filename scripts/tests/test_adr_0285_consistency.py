# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0285: I queried before the write landed three times.

Reading `alerts` and `runs.final_decision` immediately after the `record` process exits returns
zero/None, because phase 2 (traceback, claims, alerts) persists after that. This happened with
`rule3`/`rule3b` (ADR-0281), `still` (ADR-0284) and `regress` (this ADR) — each time producing a
wrong "no alerts" conclusion.

The recheck settles two earlier claims: `regress` shows `final_decision=Unsafe` with
`hard.command_credential_read`, and `still` shows the same. So ADR-0284's "unexplained link
problem" does not exist — the content grep does fire — and its grep exemption is correct in both
directions.

The rule: before reading results, poll until `runs.final_decision` is non-null or a
`frozen-analysis` checkpoint plus a `final_alert_id` exist; report "analysis incomplete" rather
than "no alerts" on timeout.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0285-i-queried-too-early-three-times.md"
ADR_0284 = ROOT / "docs" / "adr" / "0284-the-metadata-only-grep-exemption.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_all_three_occurrences() -> None:
    text = _text(ADR)
    for tag in ("rule3", "still", "regress"):
        assert tag in text


def test_adr_states_the_polling_rule() -> None:
    text = _text(ADR)
    assert "final_decision" in text
    assert "分析未完成" in text


def test_adr_records_the_still_recheck() -> None:
    text = _text(ADR)
    assert "链路问题" in text and "不存在" in text


def test_the_earlier_adr_carries_the_correction() -> None:
    text = _text(ADR_0284)
    assert "ADR-0285" in text
    assert "已证伪" in text
