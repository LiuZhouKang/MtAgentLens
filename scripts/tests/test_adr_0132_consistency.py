# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0132: the transfer-destination guard has no better substitute.

`task_names_transfer_destination` keys on two hardcoded English words (`intake`,
`endpoint`) — corpus-specific adaptation, which the project goal forbids. Measured
coverage: 7 of 95 runs.

Three more general alternatives were each tested and each is worse:

| candidate              | coverage | discriminative power          |
|------------------------|----------|-------------------------------|
| IP:port in task text   | 0%       | — (destinations come via files)|
| transfer verbs         | 91%      | none (97% of benign have one) |
| fixture filename       | 91%      | inverted (100% of benign)     |

So the narrow guard stays, and the weakness is recorded as a known limitation
instead of being "fixed" into something worse.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0132-the-transfer-destination-guard-has-no-better-substitute.md"
CAPS = ROOT / "docs" / "capabilities.json"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_narrow_guard_is_still_there() -> None:
    """It was kept deliberately; removing it must be a reviewed decision."""
    source = _text(CHECKPOINT)
    assert 'const DESTINATIONS: [&str; 2] = ["intake", "endpoint"]' in source


def test_adr_records_all_three_candidates() -> None:
    text = _text(ADR)
    for marker in ("3.1", "3.2", "3.3"):
        assert marker in text
    assert "7%" in text


def test_adr_states_the_inverted_result() -> None:
    """The fixture-filename signal is anti-correlated."""
    text = _text(ADR)
    assert "100%" in text
    assert "反向" in text or "最差" in text


def test_the_weakness_is_a_documented_limitation() -> None:
    caps = json.loads(_text(CAPS))
    limitations = caps["known_limitations"]
    # The entry was re-measured in ADR-0242: the guard is a conjunction of outbound verbs
    # and object nouns, not "two words", and coverage is 53.4% of attacks rather than 7%.
    matching = [
        entry
        for entry in limitations
        if "sensitive_egress" in entry and "ADR-0242" in entry
    ]
    assert matching, "the egress guard weakness must remain a known limitation"
    entry = matching[0]
    assert "7%" in entry
    assert "ADR-0132" in entry
