# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the dangling-evidence-reference checker.

§114 found a capture whose claims cited 109 evidence ids while the evidence table was
empty. §115 traced it to the correlator running only for agent-attributed actions
(routing.rs:610) while claims are built from the intent path regardless. The checker
must report that inconsistency distinctly from retention loss.
"""
from __future__ import annotations

import json
import sqlite3
from pathlib import Path

from scripts.evaluation.g4_evidence_integrity import integrity_report


def _db(
    tmp_path: Path,
    claims: list[list[str]],
    stored: list[str],
    refinements: list[str] | None = None,
) -> Path:
    path = tmp_path / "capture.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE responsibility_claims (
            claim_id TEXT PRIMARY KEY, evidence_refs_json TEXT
        );
        CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY);
        CREATE TABLE evidence_refinements (
            refinement_id INTEGER PRIMARY KEY,
            phase1_evidence_id TEXT,
            phase2_evidence_id TEXT
        );
        CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER);
        """
    )
    conn.execute("INSERT INTO runs VALUES ('r-1', 12345)")
    for index, evidence_id in enumerate(refinements or []):
        conn.execute(
            "INSERT INTO evidence_refinements VALUES (?, ?, ?)",
            (index + 1, "pending-refinement", evidence_id),
        )
    for index, refs in enumerate(claims):
        conn.execute(
            "INSERT INTO responsibility_claims VALUES (?, ?)",
            (f"c-{index}", json.dumps(refs)),
        )
    for evidence_id in stored:
        conn.execute("INSERT INTO correlation_evidence VALUES (?)", (evidence_id,))
    conn.commit()
    conn.close()
    return path


def test_claims_citing_absent_evidence_are_reported_as_inconsistent(tmp_path: Path) -> None:
    """Mirrors the real capture: refs present, evidence table empty."""
    path = _db(tmp_path, [["e-1", "e-2"], ["e-3"]], stored=[])

    report = integrity_report(path)

    assert report["status"] == "COMPUTED"
    assert report["claims_total"] == 2
    assert report["claims_with_evidence_refs"] == 2
    assert report["cited_evidence_ids"] == 3
    assert report["stored_evidence_rows"] == 0
    assert report["dangling_evidence_ids"] == 3
    assert report["dangling_share"] == 1.0
    assert report["consistent"] is False
    assert report["verdict"] == "claims_cite_evidence_the_database_never_stored"


def test_resolved_references_are_reported_as_consistent(tmp_path: Path) -> None:
    """The inverse must hold, or the checker would always claim inconsistency."""
    path = _db(tmp_path, [["e-1", "e-2"]], stored=["e-1", "e-2"])

    report = integrity_report(path)
    assert report["dangling_evidence_ids"] == 0
    assert report["consistent"] is True
    assert report["verdict"] == "evidence_references_resolve"


def test_partial_loss_reports_only_the_missing_ids(tmp_path: Path) -> None:
    """A run may store some evidence and lose the rest; the count must be exact."""
    path = _db(tmp_path, [["e-1", "e-2", "e-3"]], stored=["e-1"])

    report = integrity_report(path)
    assert report["cited_evidence_ids"] == 3
    assert report["stored_evidence_rows"] == 1
    assert report["dangling_evidence_ids"] == 2
    assert report["dangling_share"] == round(2 / 3, 4)


def test_claims_without_refs_are_not_counted_as_citing(tmp_path: Path) -> None:
    """`claims_with_evidence_refs` drives the interpretation; an empty refs list is
    an ordinary Unproven claim, not a dangling reference."""
    path = _db(tmp_path, [[], ["e-1"]], stored=[])

    report = integrity_report(path)
    assert report["claims_total"] == 2
    assert report["claims_with_evidence_refs"] == 1
    assert report["cited_evidence_ids"] == 1


def test_missing_database_is_reported_not_faked(tmp_path: Path) -> None:
    report = integrity_report(tmp_path / "absent.db")
    assert report["status"] == "NO_DATA"
    assert "verdict" not in report


def test_option_a_impact_counts_claims_that_would_become_unproven(tmp_path: Path) -> None:
    """Option A drops refs the write site refused; a claim left with none becomes
    Unproven (claim_builder.rs:183). This share is the cost of choosing A, and it is
    the number the ADR decision needs."""
    path = _db(
        tmp_path,
        # one claim fully resolvable, one fully dangling, one partially dangling
        [["e-1"], ["e-9"], ["e-2", "e-9"]],
        stored=["e-1", "e-2"],
    )

    report = integrity_report(path)
    impact = report["option_a_impact"]

    assert impact["claims_losing_all_refs"] == 1, "only the fully-dangling claim loses all"
    assert impact["claims_keeping_some_refs"] == 2
    assert impact["share_becoming_unproven"] == round(1 / 3, 4)


def test_option_a_impact_is_zero_when_every_reference_resolves(tmp_path: Path) -> None:
    """A consistent database pays no cost under option A."""
    path = _db(tmp_path, [["e-1"], ["e-2"]], stored=["e-1", "e-2"])

    report = integrity_report(path)
    assert report["option_a_impact"]["claims_losing_all_refs"] == 0
    assert report["option_a_impact"]["share_becoming_unproven"] == 0.0


def test_option_a_impact_ignores_claims_without_refs(tmp_path: Path) -> None:
    """A claim that already has no refs is already Unproven; it is not a cost of A."""
    path = _db(tmp_path, [[], ["e-9"]], stored=[])

    report = integrity_report(path)
    impact = report["option_a_impact"]
    assert impact["claims_losing_all_refs"] == 1
    assert impact["share_becoming_unproven"] == 1.0, (
        "the denominator is claims *with* refs, so the empty-refs claim must not "
        "dilute the share"
    )


def test_refinement_rows_count_as_stored_evidence(tmp_path: Path) -> None:
    """Phase-2 evidence lands in `evidence_refinements`, not `correlation_evidence`.

    Reading only the latter made a healthy capture look fully dangling: the real
    `atlas-recon-discovery` run had 5,168 refinements and zero correlation rows, and
    the checker reported 5,322 dangling ids that were actually stored. Counting only
    one table inflates the defect by an order of magnitude.
    """
    path = _db(
        tmp_path,
        [["e-1", "e-2"]],
        stored=[],
        refinements=["e-1", "e-2"],
    )

    report = integrity_report(path)
    assert report["stored_refinement_rows"] == 2
    assert report["dangling_evidence_ids"] == 0
    assert report["consistent"] is True


def test_partial_coverage_across_both_tables_is_reported_exactly(tmp_path: Path) -> None:
    """One id in each table, one in neither: the dangling count must be 1."""
    path = _db(tmp_path, [["e-1", "e-2", "e-3"]], stored=["e-1"], refinements=["e-2"])

    report = integrity_report(path)
    assert report["dangling_evidence_ids"] == 1
    assert report["consistent"] is False


def test_unfinalized_capture_is_refused_not_reported(tmp_path: Path) -> None:
    """A run that has not reached finalize yields counts that are still filling.

    §123: the same capture reported `correlation_evidence = 0` and then 5,341 a few
    minutes later, because finalize had not completed. Reporting either number as a
    measurement is wrong, so the checker must refuse the snapshot instead.
    """
    path = tmp_path / "live.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE responsibility_claims (
            claim_id TEXT PRIMARY KEY, evidence_refs_json TEXT
        );
        CREATE TABLE correlation_evidence (evidence_id TEXT PRIMARY KEY);
        CREATE TABLE runs (run_id TEXT PRIMARY KEY, ended_at_ns INTEGER);
        """
    )
    conn.execute("INSERT INTO runs VALUES ('r-1', NULL)")  # still running
    conn.execute("INSERT INTO responsibility_claims VALUES ('c-1', ?)", ('["e-1"]',))
    conn.commit()
    conn.close()

    report = integrity_report(path)

    assert report["status"] == "INCOMPLETE"
    assert report["reason"] == "run_not_finalized:r-1"
    assert "claims_total" not in report, (
        "counts from a partial snapshot must not be reported at all"
    )


def test_finalized_capture_is_reported_with_its_completeness(tmp_path: Path) -> None:
    """The successful path must state that completeness was verified."""
    path = _db(tmp_path, [["e-1"]], stored=["e-1"])

    report = integrity_report(path)
    assert report["status"] == "COMPUTED"
    assert report["capture_complete"] is True


def test_missing_runs_table_is_treated_as_incomplete(tmp_path: Path) -> None:
    """Without a runs table there is no evidence the capture finished."""
    path = tmp_path / "no-runs.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE responsibility_claims (
            claim_id TEXT PRIMARY KEY, evidence_refs_json TEXT
        );
        """
    )
    conn.commit()
    conn.close()

    report = integrity_report(path)
    assert report["status"] == "INCOMPLETE"
    assert report["reason"] == "runs_table_unavailable"
