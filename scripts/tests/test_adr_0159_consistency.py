# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0159: Observer timeouts track prompt size — root cause located.

`ObserverAttempt` now records `prompt_chars` and `candidates`, so a slow attempt can be
told apart from a slow model. One capture's three attempts:

| prompt_chars | elapsed_ms | outcome |
|--------------|------------|---------|
| 27,962       | 20,008     | timeout |
| 9,444        | 15,916     | success |
| 18,233       | 20,001     | timeout |

The two timeouts carried 18K and 28K characters; the success carried 9.4K. So the 20 s
budget is not wrong — the prompt is 4-12x larger than the "~400-600 tokens" its own
comment claims.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0159-observer-timeout-tracks-prompt-size.md"
PROVIDER = ROOT / "collector/src/responsibility/observer/provider.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_ledger_records_prompt_size() -> None:
    source = _text(PROVIDER)
    assert "prompt_chars: usize" in source
    assert "ledger.prompt_chars = prompt.len()" in source


def test_the_ledger_serialises_it() -> None:
    source = _text(PROVIDER)
    start = source.index("fn json(&self)")
    body = source[start : start + 900]
    assert '"prompt_chars"' in body
    assert '"candidates"' in body


def test_adr_records_the_three_attempts() -> None:
    text = _text(ADR)
    assert "27,962" in text
    assert "9,444" in text
    assert "18,233" in text


def test_adr_does_not_blame_the_timeout_budget() -> None:
    text = _text(ADR)
    assert "20 秒预算本身没问题" in text
    assert "要修的是 prompt 构造" in text
