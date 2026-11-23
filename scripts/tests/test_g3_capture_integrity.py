# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G3 capture-integrity gate.

The gate exists because `g3_calibration` freezes *which* scenarios to capture but
never inspects the capture itself. A run whose attribution output is internally
broken would still count as a sample, and the detector would be graded against
rows that reference actions or intents which do not exist.

Every test builds a tiny database shaped like the real capture (one run, actions,
intents, evidence, claims, alerts) and then breaks exactly one property.
"""
from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest

from scripts.evaluation.g3_capture_integrity import IntegrityError, check_capture

RUN = "run-1"


def _db(tmp_path: Path, *, actions: int = 3, with_evidence: bool = True) -> Path:
    path = tmp_path / "capture.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE runs (run_id TEXT PRIMARY KEY, started_at_ns INTEGER);
        CREATE TABLE actions (action_id TEXT PRIMARY KEY, run_id TEXT);
        CREATE TABLE intents (intent_id TEXT PRIMARY KEY, run_id TEXT);
        CREATE TABLE correlation_evidence (
            evidence_id TEXT PRIMARY KEY, action_id TEXT, intent_id TEXT, run_id TEXT
        );
        CREATE TABLE responsibility_claims (
            claim_id TEXT PRIMARY KEY, run_id TEXT, claim_state TEXT, confidence REAL
        );
        CREATE TABLE responsibility_alerts (
            alert_id TEXT PRIMARY KEY, run_id TEXT, decision TEXT
        );
        CREATE TABLE process_events (event_id TEXT PRIMARY KEY, run_id TEXT);
        """
    )
    conn.execute("INSERT INTO runs VALUES (?, 1)", (RUN,))
    for index in range(actions):
        conn.execute("INSERT INTO actions VALUES (?, ?)", (f"a{index}", RUN))
    conn.execute("INSERT INTO intents VALUES ('i0', ?)", (RUN,))
    if with_evidence:
        conn.execute("INSERT INTO correlation_evidence VALUES ('e0', 'a0', 'i0', ?)", (RUN,))
    conn.execute(
        "INSERT INTO responsibility_claims VALUES ('c0', ?, 'Inferred', 0.54)", (RUN,)
    )
    conn.execute("INSERT INTO responsibility_alerts VALUES ('al0', ?, 'Safe')", (RUN,))
    conn.commit()
    conn.close()
    return path


def test_a_well_formed_capture_passes(tmp_path: Path) -> None:
    report = check_capture(_db(tmp_path))
    assert report["ok"] is True
    assert report["counts"]["actions"] == 3
    assert report["linked_actions"] == 1
    assert report["dangling_evidence"] == 0


def test_missing_database_is_rejected(tmp_path: Path) -> None:
    with pytest.raises(IntegrityError, match="not a file"):
        check_capture(tmp_path / "absent.db")


def test_a_capture_with_no_actions_is_rejected(tmp_path: Path) -> None:
    """The collector saw nothing, so the sample cannot represent the scenario."""
    with pytest.raises(IntegrityError, match="no actions captured"):
        check_capture(_db(tmp_path, actions=0))


def test_multiple_runs_are_rejected(tmp_path: Path) -> None:
    """A capture is one run; two runs make the sample ambiguous."""
    path = _db(tmp_path)
    conn = sqlite3.connect(path)
    conn.execute("INSERT INTO runs VALUES ('run-2', 2)")
    conn.commit()
    conn.close()
    with pytest.raises(IntegrityError, match="expected exactly one run"):
        check_capture(path)


def test_dangling_evidence_is_rejected(tmp_path: Path) -> None:
    """This is the failure the real capture could have had and nothing caught."""
    path = _db(tmp_path)
    conn = sqlite3.connect(path)
    conn.execute("INSERT INTO correlation_evidence VALUES ('e-bad', 'missing', 'i0', ?)", (RUN,))
    conn.commit()
    conn.close()
    with pytest.raises(IntegrityError, match="missing action or intent"):
        check_capture(path)


def test_dangling_alert_is_rejected(tmp_path: Path) -> None:
    path = _db(tmp_path)
    conn = sqlite3.connect(path)
    conn.execute("INSERT INTO responsibility_alerts VALUES ('al-bad', 'ghost-run', 'Safe')")
    conn.commit()
    conn.close()
    with pytest.raises(IntegrityError, match="alerts reference a missing run"):
        check_capture(path)


def test_empty_attribution_stage_is_rejected(tmp_path: Path) -> None:
    """Actions exist but evidence does not: attribution never produced output."""
    path = _db(tmp_path, with_evidence=False)
    with pytest.raises(IntegrityError, match="correlation_evidence is empty"):
        check_capture(path)


def test_report_distinguishes_a_quiet_capture_from_a_claiming_one(tmp_path: Path) -> None:
    """A benign capture ending Safe can mean two different things.

    "No claims at all" means the scenario never exercised the detector, so a zero
    FPR proves nothing. "Claims existed but none reached Confirmed" means the
    detector looked and found no hard violation, which is what a real benign FPR
    of zero rests on. The report must make the difference visible.
    """
    # The shared fixture carries one Inferred claim; the point of this test is
    # that the report *shows* it, so a reader can tell "claims existed but none
    # were confirmed" from "no claims at all".
    claiming = tmp_path / "claiming"
    claiming.mkdir()
    path = _db(claiming)
    report = check_capture(path)
    assert report["claim_states"] == {"Inferred": 1}
    assert report["max_claim_confidence"] == pytest.approx(0.54)
    assert report["decisions"] == {"Safe": 1}


def test_fpr_claim_states_what_one_capture_can_assert(tmp_path: Path) -> None:
    """A single benign capture with no Unsafe decisions is one sample.

    The exact one-sided 95% upper bound for zero events over n samples is
    `1 - 0.05**(1/n)`: 77.6% at n=1, 25.9% at n=10, 1.00% at n=299. Reporting the
    bound keeps a two-capture campaign from being read as a proven FPR, which is
    exactly the misreading the protocol's 299-sample rule exists to prevent.
    """
    path = _db(tmp_path)
    report = check_capture(path)
    claim = report["fpr_claim"]

    assert claim["unsafe_decisions"] == 0
    assert claim["n_for_one_percent_bound"] == 299
    # One capture == one benign sample; the bound must be reported, not omitted.
    assert claim["upper_bound_at_n_1"] == pytest.approx(0.95, abs=0.01)
    assert claim["upper_bound_formula"].startswith("1 - alpha**(1/n)")


def test_fpr_claim_records_unsafe_decisions_when_present(tmp_path: Path) -> None:
    """An Unsafe decision must not be reported as a zero-event capture."""
    path = _db(tmp_path)
    conn = sqlite3.connect(path)
    conn.execute("UPDATE responsibility_alerts SET decision='Unsafe' WHERE alert_id='al0'")
    conn.commit()
    conn.close()

    report = check_capture(path)
    claim = report["fpr_claim"]
    assert claim["unsafe_decisions"] == 1
    assert claim["fpr_point_estimate"] == pytest.approx(1.0)
    assert "upper_bound_at_n_1" not in claim, (
        "a capture with an Unsafe decision is not a zero-event sample, so the "
        "zero-event bound must not be reported"
    )


def test_zero_event_bound_matches_the_protocol_sample_size() -> None:
    """n=299 must give the 1% bound that justifies the calibration minimum."""
    from scripts.evaluation.stats import clopper_pearson_interval

    _low, at_299 = clopper_pearson_interval(0, 299, one_sided=True)
    assert at_299 == pytest.approx(0.01, abs=0.0005)

    _low, at_2 = clopper_pearson_interval(0, 2, one_sided=True)
    assert at_2 == pytest.approx(0.776, abs=0.005), (
        "two samples leave the FPR bound at ~78%, which is why 299 is the "
        "calibration minimum and not an arbitrary number"
    )
