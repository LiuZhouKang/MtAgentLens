# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0235: the UI called evidence strength a probability.

ADR-0215/0216 changed what `alert.confidence` means: for an engine-only Unsafe it is the
rule evidence's strength (one hard rule, no Observer corroboration → 0.75), not the
likelihood the run is unsafe. The UI rendered "置信度 75%", which reads as "75% sure it is
unsafe" — a promise the number never made.

`frontend/lib/confidence-label.ts` names it 证据强度 and carries a hint saying it is not a
probability; the incident rail shows that hint in the fact's detail line, and the live feed's
aria-label says it too.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LABEL = ROOT / "frontend/lib/confidence-label.ts"
RAIL = ROOT / "frontend/components/command-center/incident-rail.tsx"
FEED = ROOT / "frontend/components/live/live-alert-feed.tsx"
TEST = ROOT / "frontend/__tests__/confidence-label.test.ts"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_helper_names_evidence_not_confidence() -> None:
    source = _text(LABEL)
    assert "证据强度" in source
    assert "不是概率" in source


def test_the_rail_uses_it() -> None:
    source = _text(RAIL)
    assert "label: '证据强度'" in source
    assert "label: '置信度'" not in source


def test_the_live_feed_aria_label_says_it() -> None:
    source = _text(FEED)
    assert "证据强度" in source
    assert "置信度 ${" not in source


def test_the_unit_test_exists() -> None:
    assert "confidenceLabel" in _text(TEST)


def test_adr_records_the_distinction_it_did_not_check() -> None:
    """`evidence.confidence` may genuinely be a probability; the ADR keeps that open."""
    text = _text(ROOT / "docs" / "adr" / "0235-the-ui-called-evidence-strength-a-probability.md")
    assert "`evidence.confidence` 可能是" in text
