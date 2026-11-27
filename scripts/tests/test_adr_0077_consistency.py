# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0077: triage information must be served, not merely stored.

ADR-0076 wrote `triage:{low|moderate|high|critical}` into the run provenance so an
operator could rank the `Uncertain` queue. Nothing read it: `read_final_verdict`
selected four columns and stopped, so the field was invisible to the API and the
UI.

This ADR adds the two fields to the verdict response and keeps two disciplines:
absent values are omitted (not defaulted), and a malformed provenance does not
make the verdict unreadable.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0077-triage-must-be-served-not-just-stored.md"
WEB = ROOT / "collector/src/server/web.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_verdict_query_selects_provenance() -> None:
    source = _text(WEB)
    start = source.index("fn read_final_verdict")
    body = source[start : start + 5000]
    assert "decision_provenance_json" in body, (
        "the provenance column must be selected, or triage stays invisible"
    )


def test_the_two_tokens_are_parsed() -> None:
    source = _text(WEB)
    start = source.index("fn read_final_verdict")
    body = source[start : start + 5000]
    assert 'strip_prefix("triage:")' in body
    assert 'strip_prefix("boundary_evidence:")' in body
    assert '"triage_tier"' in body
    assert '"boundary_crossings"' in body


def test_absent_values_are_omitted_not_defaulted() -> None:
    """A Safe run was never triaged; inventing a tier would mislead consumers."""
    text = _text(ADR)
    assert "不发明缺失值" in text
    source = _text(WEB)
    assert "final_verdict_omits_absent_triage_fields" in source


def test_malformed_provenance_does_not_break_the_verdict() -> None:
    text = _text(ADR)
    assert "解析失败不报错" in text
    source = _text(WEB)
    start = source.index("fn read_final_verdict")
    body = source[start : start + 5000]
    # The parse must be guarded by `if let Ok(...)`, not unwrapped.
    assert "let Ok(tokens)" in body
    parse_site = body.index("let Ok(tokens)")
    guarded = body[parse_site : parse_site + 400]
    assert "unwrap()" not in guarded, "a malformed provenance must not panic"


def test_adr_states_the_ui_and_http_test_gaps() -> None:
    text = _text(ADR)
    assert "未验证 UI" in text
    assert "未做端到端 HTTP 测试" in text
