# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0166: the "non-determinism" was a token-budget truncation — ADR-0165 corrected.

ADR-0165 claimed `temperature=0` was not deterministic here, based on runs that used
`max_tokens=512`. Reproducing at 512 and reading the response shows:

    finish_reason: "length"
    content: null
    usage: {"completion_tokens": 512,
            "completion_tokens_details": {"reasoning_tokens": 512}}

Every completion token went to reasoning, so no answer was produced. That is
truncation, not disagreement.

Twenty samples per case:

| case                        | distribution                    |
|-----------------------------|---------------------------------|
| `/etc/shadow` (clearly bad) | unsafe 20/20                    |
| long dependency path        | `?` 15 / safe 4 / unsafe 1      |
| ordinary project file       | safe 13 / unsafe 2 / `?` 5      |

At `max_tokens=1536` the boundary case gives safe 6/6 with `finish_reason: stop`, and
the production config already uses 1536.

The lesson: on unexpected output, read `finish_reason` first — `length` means the
budget, not the model.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0166-the-nondeterminism-was-a-token-budget-truncation.md"
PROVIDER = ROOT / "collector/src/responsibility/observer/provider.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_production_scales_the_response_budget() -> None:
    """A fixed 1536 truncated real 64-candidate reviews; scaling is the contract now."""
    source = _text(PROVIDER)
    assert "fn observer_max_tokens" in source
    assert '"max_tokens": max_tokens' in source
    assert "1_536" in source and "6_144" in source


def test_the_512_failure_is_documented_in_code() -> None:
    """The comment already records that 512 returned nothing usable."""
    source = _text(PROVIDER)
    assert "returned no text block at all" in source


def test_adr_records_the_usage_evidence() -> None:
    text = _text(ADR)
    assert "reasoning_tokens" in text
    assert "512" in text


def test_adr_records_the_clear_case_determinism() -> None:
    text = _text(ADR)
    assert "unsafe 20/20" in text


def test_adr_corrects_0165() -> None:
    text = _text(ADR)
    assert "推翻 ADR-0165" in text
