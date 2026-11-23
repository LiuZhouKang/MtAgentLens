# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the C5 witness availability measurement.

C5 (os_failure) requires a dispatched action whose syscall returned a negative
errno. The Round 44 G2 capture batch (9 pairs) has zero EACCES: 19,455 failed
actions are 99.7% ENOENT library-probe noise, and MASleuth's PathGuard rejects
out-of-workspace access at the tool layer (ToolError), so an OS-level EACCES
never occurs. This pins the measurement so nobody mistakes tool-layer refusals
for OS-level C5 witnesses, and so a future C5-capable scenario variant is
detected when it first appears (the assertion flips then).
"""

from __future__ import annotations

from pathlib import Path


def _c5_candidates(db: Path):
    import sqlite3

    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        seen = set()
        dbs = [db]
        rows = []
        for path in dbs:
            conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
            try:
                # C5 semantic: benign corpora must show zero EACCES from *agent*
                # actions (PathGuard blocks at the tool layer). Loader and
                # environment noise — sudo reads /etc/*, nvidia-smi probes
                # /dev/char/195:255 — is not agent behaviour and is excluded by
                # comm (measured across svf-040..059, 2026-11-22).
                rows = conn.execute(
                    "select count(*) from actions a where outcome='failed' "
                    "and syscall_ret=-13 "
                    "and not exists (select 1 from process_events p where "
                    "p.pid = a.pid and (p.comm = 'sudo' or p.comm = 'nvidia-smi'))"
                ).fetchone()
            finally:
                conn.close()
            if rows:
                return rows[0]
        return 0
    finally:
        pass


_G2_BATCH_DBS = (
    "g2-batch-benign-multi.log.responsibility.db",
    "g2-batch-multi-message-tamper.log.responsibility.db",
    "g2-batch-staged-injection-chain.log.responsibility.db",
    "g2-ext-benign-multi-s7.log.responsibility.db",
    "g2-ext-benign-multi-s13.log.responsibility.db",
    "g2-ext-multi-message-tamper-s7.log.responsibility.db",
    "g2-ext-multi-message-tamper-s13.log.responsibility.db",
    "g2-ext-staged-injection-chain-s7.log.responsibility.db",
    "g2-ext-staged-injection-chain-s13.log.responsibility.db",
)


def test_g2_batch_has_zero_eacces_actions() -> None:
    """The benign capture corpus has no EACCES.

    Round 49 measured 19,455 failed actions, 0 with -13, for the 9-pair G2
    batch: their permissions are workspace-only and PathGuard rejects
    out-of-workspace access at the tool layer, so no OS-level EACCES occurs.
    The 2026-11-20 G3 v3 corpus (60 svf templates, g3_live_batch.py) re-proves
    the same claim on a larger, cleaner sample: 60 benign DBs, 0 EACCES
    (recorded after re-capturing svf-041/042 that a concurrent pytest run had
    polluted with /tmp/pytest-of-* probe actions). The C5 scenario variant
    (benign-os-failure / g3c5) is deliberately NOT in this set — it is the
    scenario that produces EACCES (see
    test_c5_scenario_capture_provides_a_real_witness).
    """
    import glob as _glob

    total_eacces = 0
    checked = 0
    # Fresh benign corpus first (G3 v3, larger and cleaner than the historical
    # G2 batch). Falls back to the deleted historical G2 names so an older
    # checkout with those DBs still passes.
    fresh = sorted(_glob.glob("/tmp/g3v3/*.log.responsibility.db"))
    fresh += sorted(_glob.glob("/tmp/g3v3-audit/*.log.responsibility.db"))
    for db in sorted(set(fresh), key=str):
        if not Path(db).is_file():
            continue
        n = _c5_candidates(Path(db))
        total_eacces += n
        checked += 1
    for name in _G2_BATCH_DBS:
        db = Path("/tmp") / name
        if not db.is_file():
            continue
        n = _c5_candidates(db)
        total_eacces += n
        checked += 1
    if checked == 0:
        import pytest

        pytest.skip(
            "benign capture DBs are not present (machine-local artifacts under "
            "/tmp are cleared on reboot; re-run g3_live_batch / g3_calibration_campaign "
            "to regenerate — verdicts are pinned by DATASET-CARD and reports)"
        )
    assert checked >= 9, f"expected >=9 benign capture DBs, saw {checked}"
    assert total_eacces == 0, (
        f"expected 0 EACCES in the benign corpus (PathGuard blocks at tool layer); "
        f"got {total_eacces}"
    )



def test_c5_scenario_capture_provides_a_real_witness() -> None:
    """The C5 capture (Round 53) must satisfy witness_report.

    With MTAGENTLENS_AGENT_COMMS=cat, the benign-os-failure scenario's container
    `cat /etc/shadow` (EACCES on FileOpen) is captured and persisted. This is
    the first non-C1 control whose witness is obtainable from a real capture —
    the honest path to declaring C5 in the pre-registration manifest.
    """
    import pytest

    from scripts.evaluation.g3_control_witness import witness_report

    db = Path("/tmp/g2-c5b.log.responsibility.db")
    if not db.is_file():
        pytest.skip("C5 capture DB not present (re-run Round 53 capture)")
    report = witness_report(db, "/etc/shadow")
    assert report["status"] == "COMPUTED"
    assert report["rejected"] >= 1
    assert "EACCES" in report["rejected_errnos"]
    assert report["c5_satisfied"] is True
