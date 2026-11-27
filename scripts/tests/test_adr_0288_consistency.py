# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0288: the nine alert-less runs are correct.

ADR-0287 found 9 captures with `final_decision='Uncertain'` and no `final_alert_id`, and asked
whether that is by design. It is: all 9 have `actions=0`, so the verdict starts as Safe
(`final_decision.rs:507`) and `checkpoint.rs:711` downgrades it to Uncertain when capture quality
is unhealthy — "absence of a detected violation cannot establish a safe run".

The API already handles this: `read_final_verdict` selects from `runs`, with `alert_id` as
`Option<String>`, so such a run is served as `{"decision":"Uncertain","alert_id":null}` rather
than disappearing because it has no alert row.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FINAL = ROOT / "collector/src/responsibility/classification/final_decision.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"
WEB = ROOT / "collector/src/server/web.rs"
ADR = ROOT / "docs" / "adr" / "0288-the-nine-alertless-runs-are-correct.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_downgrade_rule_exists() -> None:
    source = _text(CHECKPOINT)
    assert "cannot establish a safe run" in source
    assert "verdict.decision = AlertDecision::Uncertain;" in source


def test_the_no_observations_path_exists() -> None:
    assert '"no_observations"' in _text(FINAL)


def test_the_api_serves_a_null_alert_id() -> None:
    source = _text(WEB)
    start = source.index("fn read_final_verdict")
    body = source[start : start + 2200]
    assert 'FROM runs WHERE run_id' in body
    assert '"alert_id": row.get::<_, Option<String>>(3)' in body


def test_adr_records_the_all_zero_actions() -> None:
    text = _text(ADR)
    assert "actions=0" in text or "全部是 0 action" in text
