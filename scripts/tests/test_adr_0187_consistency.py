# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0187: per-run state is reset at run start.

ADR-0186 left open whether `UNCLASSIFIED_TOOLS` should survive across runs. `start_run`
answers it: it resets `provenance`, `review_evidence`, the attribution actor and a dozen
counters, with the comment "No Observer verdict or provenance span may survive into a new
run."

The unclassified-tool record is the same kind of data — what *this run* encountered — so
it now resets there too. The environment variables that declare extra tools stay
process-level: they are deployment configuration, not observation.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0187-per-run-state-is-reset-at-run-start.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_reset_runs_at_run_start() -> None:
    source = _text(RUNTIME)
    start = source.index("let run_id = uuid::Uuid::new_v4().to_string();")
    window = source[max(0, start - 400) : start + 200]
    assert "reset_unclassified_tool_names()" in window


def test_run_start_still_resets_the_other_per_run_state() -> None:
    """The reset belongs with the existing per-run clears."""
    source = _text(RUNTIME)
    assert "self.provenance.clear();" in source
    assert "No Observer verdict or provenance span may survive" in source


def test_adr_records_the_scope_distinction() -> None:
    text = _text(ADR)
    assert "进程级" in text
    assert "per-run" in text


def test_adr_records_the_completed_static_audit() -> None:
    """Five process-level statics were audited; all are configuration, not observation."""
    text = _text(ADR)
    assert "AGENT_COMM_OVERRIDE" in text
    assert "无同类缺陷" in text
