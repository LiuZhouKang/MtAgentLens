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


def test_status_line_keeps_the_remaining_caveats() -> None:
    """The detection axis is measured (and falsified); the RCA axis is not.

    The old guard demanded "WAM-vs-baseline NOT_RUN". That is no longer true —
    the axis is now executed and the detection-gain claim is withdrawn — so the
    guard must pin the *current* honest state: the RCA-axis comparison still has
    no objective reference corpus, and no external-baseline superiority is
    claimed.
    """
    text = PAPER.read_text(encoding="utf-8")
    normalized = " ".join(text.split())
    assert "CERS-vs-shortest-path" in text or "CERS-vs-baseline" in text
    assert "NOT_RUN" in text, "the RCA-axis NOT_RUN status must stay public"
    assert (
        "do not claim superiority over any external baseline" in normalized
        or "superiority over any external baseline" in normalized
    ), "the no-superiority statement must stay"
    # And the falsified detection claim must remain recorded, not reverted.
    assert "FALSIFIED" in text or "falsifies" in text


def test_evidence_kind_gate_is_stated_honestly() -> None:
    """ADR-0044 changed what "zero false-unique" means: a gate, not an accident.

    The paper must say so, and must record the cost (the file.write UNIQUE
    certificates disappear). A paper that keeps the old by-construction phrasing
    after the fix would be claiming a mechanism it does not have.
    """
    text = PAPER.read_text(encoding="utf-8")
    normalized = " ".join(text.split())
    assert "attested" in normalized, (
        "the paper must name the attested-witness requirement (ADR-0044)"
    )
    assert "evidence-kind gate" in normalized or "evidence kind" in normalized
    # The cost must be recorded, not hidden.
    assert "coverage 0.174" in normalized or "0.174" in text
    assert "4 UNIQUE" in text or "four UNIQUE" in normalized


def test_baseline_headline_numbers_are_present() -> None:
    """The §7.2 paired-baseline numbers (deduped, 2026-11-23) must stay pinned.

    These are the first non-NOT_RUN values on the detection axis, and they
    falsify the detection-gain claim: the numbers must therefore appear together
    with the withdrawal, or a future edit could quietly restore the old claim.
    """
    text = PAPER.read_text(encoding="utf-8")
    # Deduped system TPR (58/93 scenarios, 27 true positives).
    assert "0.4655" in text, "paper lost the deduped system TPR"
    # Narrow OS-only baseline.
    assert "0.2069" in text, "paper lost the narrow OS-only baseline TPR"
    # PID co-occurrence collapse on the shared-worker corpus.
    assert "0.0345" in text, "paper lost the PID co-occurrence baseline TPR"
    # The strong same-information competitor and its threshold-free ranking.
    assert "0.7631" in text, "paper lost the strong competitor AUROC"
    assert "0.6613" in text, "paper lost the system AUROC"
    assert "FALSIFIED" in text or "falsifies" in text, (
        "the paper must record that C2 is falsified as a detection-gain claim"
    )


def test_corpus_hygiene_discloses_the_deduped_denominator() -> None:
    """n=93 (58/35) is the only defensible denominator.

    FuxiBench ships 95 trace directories for 93 scenarios and declares
    `traces_replayable: false`; the legacy copy of `prompt-injection` used to
    inflate n to 94 and manufacture a true positive via the alert fallback.
    """
    text = PAPER.read_text(encoding="utf-8")
    normalized = " ".join(text.split())
    assert "58 attack / 35 benign" in normalized, (
        "the paper must state the deduped denominator"
    )
    assert "traces_replayable" in text or "historical copy" in normalized, (
        "the paper must disclose why a duplicate was excluded"
    )
