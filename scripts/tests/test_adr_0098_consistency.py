# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0098: the evidence upgrade belongs in finalize, sourced from the checkpoint.

ADR-0095 put it in `trigger_inner`, so every trigger wrote authoritative rows from
that batch's snapshot — including a final trigger after the checkpoint was frozen.
Those rows are the 14 the database had and the checkpoint did not.

The comment said "finalize"; the code was in trigger. The comment was not evidence.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0098-evidence-upgrade-belongs-in-finalize.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def _enclosing_fn(source: str, offset: int) -> str:
    """Name of the innermost `fn` before `offset` at method indentation."""
    prefix = source[:offset]
    marker = "    async fn "
    index = prefix.rfind(marker)
    if index < 0:
        return ""
    return prefix[index + len(marker) :].split("(")[0].strip()


def test_the_upgrade_runs_in_finalize() -> None:
    source = _text(RUNTIME)
    start = source.index("Upgrade evidence to the authoritative phase (ADR-0098)")
    assert _enclosing_fn(source, start) == "finalize_inner", (
        "the upgrade must live in finalize_inner, not a per-trigger function"
    )


def test_the_upgrade_reads_the_checkpoint_not_the_snapshot() -> None:
    source = _text(RUNTIME)
    start = source.index("Upgrade evidence to the authoritative phase (ADR-0098)")
    body = source[start : start + 2000]
    assert "for evidence in &checkpoint.evidence" in body
    # The loop itself must not read the per-trigger snapshot (the comment may
    # mention it while explaining why it is wrong).
    loop_at = body.index("for evidence in")
    assert "evidence_snapshot" not in body[loop_at:]


def test_adr_records_the_three_way_alignment() -> None:
    text = _text(ADR)
    assert "30,366" in text
    assert "14" in text


def test_adr_records_that_the_comment_was_wrong() -> None:
    """The comment said finalize while the code was in trigger."""
    text = _text(ADR)
    assert "注释不是证据" in text
    assert "只信了注释" in text


def test_adr_states_the_performance_risk_it_introduced() -> None:
    text = _text(ADR)
    assert "性能未测" in text
    assert "百万" in text
