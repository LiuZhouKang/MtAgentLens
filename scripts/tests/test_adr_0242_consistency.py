# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0242: the egress guard's coverage was understated, and its real rate is unmeasured.

Entry 30 said `hard.sensitive_egress` used "two hard-coded English words (intake, endpoint)"
covering "about 7% of scenarios (7 of 95)". Three things were wrong: the guard is a
conjunction of 7 outbound verbs and 5 object nouns; `endpoint` is not in the list; and
re-measuring against the frozen ground truth gives 31/58 attacks (53.4%) and 3/35 benign
(8.6%), not 7%.

The error was in the understating direction — like the other stale figures found recently
(HTTP/2 "not parsed", ring buffer "128 MiB"). Understating is as harmful as overstating: it
makes a guard that catches over half the attacks look worthless.

The 53.4% is a text-level upper bound. Scanning all local captures found 115 UserPrompt
intents and zero hits, but those come from benign-shell scenarios whose task text never names
an outbound verb or object noun, so the real trigger rate remains unmeasured.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs/capabilities.json"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_entry_now_states_the_measured_rates() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][30]
    assert "31/58" in entry
    assert "3/35" in entry
    assert "ADR-0242" in entry


def test_the_entry_no_longer_claims_two_words() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][30]
    assert "两个硬编码英文词" not in entry
    assert "conjunction" in entry


def test_the_code_matches_the_documented_shape() -> None:
    source = _text(CHECKPOINT)
    start = source.index("fn task_authorizes_bulk_egress")
    body = source[start : start + 900]
    assert "OUTBOUND" in body and "OBJECT" in body
    assert "transmit" in body
    assert "endpoint" not in body


def test_adr_records_the_understating_direction() -> None:
    text = _text(ROOT / "docs" / "adr" / "0242-the-egress-guard-coverage-was-understated.md")
    assert "低估" in text
    assert "低估与高估一样有害" in text


def test_adr_admits_the_real_rate_is_unmeasured() -> None:
    text = _text(ROOT / "docs" / "adr" / "0242-the-egress-guard-coverage-was-understated.md")
    assert "真实触发率仍未测" in text
