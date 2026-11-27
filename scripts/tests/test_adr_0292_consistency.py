# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0292: the missing-table fixes are safe, checked against their consumers.

ADR-0291 left two risks open: a status change might fail a gate, and a count change might crash a
consumer. Both are now checked.

`subagents-security-response` aggregates unknown statuses into `indeterminate_count` and has an
`indeterminate` overall result, so the change cannot crash it — and it matches the file's own
"no DB" path, which already returned `indeterminate`. `g4_certificate_audit` has no Python
consumer at all; it prints JSON.

What remains open: the verifier has no behavioural tests for any of its three paths, and if a CI
gate requires `overall == "pass"` the change would make the "no alert table" case fail — which is
correct if that means an unfinished run, and wrong if zero alerts is the expected baseline.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VERIFIER = ROOT / "env/scripts/verifiers/subagents-security-response.py"
ADR = ROOT / "docs" / "adr" / "0292-the-missing-table-fixes-are-safe.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_aggregator_has_an_indeterminate_bucket() -> None:
    source = _text(VERIFIER)
    assert "indeterminate_count += 1" in source
    assert 'overall = "indeterminate"' in source


def test_the_no_db_path_uses_the_same_status() -> None:
    """Both "no DB" and "no table" must land on `indeterminate`."""
    source = _text(VERIFIER)
    assert source.count('"status": "indeterminate"') >= 3


def test_adr_records_both_risks_closed() -> None:
    text = _text(ADR)
    assert "不会崩溃" in text
    assert "无 Python 消费者" in text


def test_adr_keeps_the_ci_question_open() -> None:
    text = _text(ADR)
    assert "CI" in text
    assert "未验证" in text
