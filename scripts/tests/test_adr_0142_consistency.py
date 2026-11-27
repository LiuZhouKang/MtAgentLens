# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0142: the WAM freeze needs an actor snapshot — the ordering defect cannot be
fixed by moving a line.

ADR-0141 corrected the picture: WAM *does* work (a fresh capture reports
`staged_claims: 3`), but `frozen-analysis.wam_assessments` is `None` because the
checkpoint is serialised at runtime.rs:4179 while the assessments are only
available after `close_research_plane` at :4817.

The reason a simple move fails: `wam_engine` lives inside the attribution actor, and
the snapshot only exists after `close()` + `wait_closed()`. Fixing it needs the actor
to expose a read-only snapshot — a concurrency change, not a relocation.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0142-the-wam-freeze-needs-an-actor-snapshot.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_actor_owns_the_close_sequence() -> None:
    source = _text(RUNTIME)
    start = source.index("async fn close_research_plane")
    body = source[start : start + 2000]
    assert "actor.close()" in body
    assert "wait_closed" in body


def test_the_ordering_is_unchanged() -> None:
    """The defect is still open; this ADR explains why, it does not fix it."""
    source = _text(RUNTIME)
    checkpoint_line = source.index("wam_assessments: self.frozen_wam_assessments.clone()")
    close_call = source.index("self.close_research_plane().await;")
    assert checkpoint_line < close_call


def test_adr_records_the_measured_staging() -> None:
    text = _text(ADR)
    assert "staged_claims" in text
    assert "3" in text


def test_adr_names_the_two_bigger_questions() -> None:
    """unstaged_facts and live_actionable matter more than the ordering."""
    text = _text(ADR)
    assert "unstaged_facts" in text
    assert "live_actionable" in text
