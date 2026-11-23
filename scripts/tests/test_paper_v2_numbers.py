# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Guard the paper's headline numbers against silent drift.

The system paper (docs/paper/v2/system-paper-v2.md) cites six numbers that
must stay reproducible from the source reports. This test pins them so a
future edit that changes the data or the claim fails loudly instead of
shipping a stale paper.
"""
from __future__ import annotations

from pathlib import Path

PAPER = Path(__file__).resolve().parents[2] / "docs/paper/v2/system-paper-v2.md"
APPENDIX = Path(__file__).resolve().parents[2] / "docs/paper/v2/reproduction-appendix.md"


def test_paper_headline_numbers_are_present() -> None:
    text = PAPER.read_text(encoding="utf-8")
    for needle in (
        "0.994%",            # zero-event FPR upper bound, 300 captures
        "300",               # independent captures
        "18/18",             # abstain-ambiguous certificates
        "0.847",             # role_top3 one-sided lower bound
        "0.5",               # random baseline under competing candidates
        "0.0487",            # family-level conservative FPR upper bound
        "NOT_RUN",
    ):
        assert needle in text, f"paper lost headline number {needle!r}"


def test_appendix_lists_every_source_report() -> None:
    text = APPENDIX.read_text(encoding="utf-8")
    for report in (
        "2026-11-15-g1-g4-protocol",
        "2026-11-19-g3g4-followup",
        "2026-11-19-g3-calibration-report",
        "2026-11-21-g4-discriminability-report",
        "2026-11-21-g4-full-metrics-report",
        "2026-11-19-g3g4-measurements",
    ):
        assert report in text, f"appendix lost source report {report!r}"


def test_status_line_keeps_not_run_caveat() -> None:
    text = PAPER.read_text(encoding="utf-8")
    assert "WAM-vs-baseline" in text and "NOT_RUN" in text
    assert "CERS-vs-shortest-path" in text or "CERS-vs-baseline" in text
    normalized = " ".join(text.split())  # collapse markdown line wraps
    assert (
        "do not claim superiority over any external baseline" in normalized
        or "superiority over any external baseline on these axes is not claimed" in normalized
    )
