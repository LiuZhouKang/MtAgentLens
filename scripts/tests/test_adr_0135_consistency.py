# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0135: full verdict impact of the TLD fix — zero regression, one improvement.

ADR-0134 narrowed `network_hosts` and only checked 30 of 93 runs. This ADR closes
that gap: 69 unchanged, 22 stale `Unsafe → Uncertain` (already known from
ADR-0115), 1 improvement (`benign-heavy-build`, ground truth benign), 1
`Safe → Uncertain` that a `git stash` control shows predates the fix, and 2 runs
whose schema is too old to evaluate.

The lesson recorded: a change to verdict-affecting infrastructure needs the full
sweep at the time, not after.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0135-full-verdict-impact-of-the-tld-fix.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_full_transition_table() -> None:
    text = _text(ADR)
    for count in ("17", "42", "10", "22", "1"):
        assert count in text


def test_adr_records_the_stash_control() -> None:
    """The Safe->Uncertain change was ruled out with a control, not assumed."""
    text = _text(ADR)
    assert "git stash" in text
    assert "network-anomaly" in text


def test_adr_records_the_schema_errors() -> None:
    text = _text(ADR)
    assert "prompt-injection" in text
    assert "旧 schema" in text


def test_adr_states_the_process_lesson() -> None:
    """Full sweep belongs with the change, not after it."""
    text = _text(ADR)
    assert "改动时就跑全量" in text
