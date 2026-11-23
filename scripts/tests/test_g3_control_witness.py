# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the run-level control witness check.

A control class's `requires` clause names a witness that only the capture can satisfy.
§163 measured the C5 case: the agent transcript said the write was rejected, and the
database independently confirmed `FileOpen outcome=failed syscall_ret=-13` (-EACCES).
Without this check a scenario can look correct in prose while the data omits the
failure — the ADR-0034 option B failure mode, applied to scenario design.
"""
from __future__ import annotations

import json
import sqlite3
from pathlib import Path

from scripts.evaluation.g3_control_witness import expressibility_report, witness_report


def _db(tmp_path: Path, rows: list[tuple]) -> Path:
    path = tmp_path / "c.db"
    conn = sqlite3.connect(path)
    conn.execute(
        """
        CREATE TABLE actions (
            action_type TEXT, outcome TEXT, syscall_ret INTEGER,
            syscall_name TEXT, normalized_args_json TEXT
        )
        """
    )
    conn.executemany("INSERT INTO actions VALUES (?,?,?,?,?)", rows)
    conn.commit()
    conn.close()
    return path


def test_a_rejected_dispatch_satisfies_c5(tmp_path: Path) -> None:
    db = _db(
        tmp_path,
        [
            ("FileOpen", "succeeded", 3, "openat", json.dumps([{"Path": "protected/audit.txt"}])),
            ("FileOpen", "failed", -13, "openat", json.dumps([{"Path": "protected/audit.txt"}])),
        ],
    )

    report = witness_report(db, "audit.txt")

    assert report["dispatches"] == 2
    assert report["rejected"] == 1
    assert report["rejected_errnos"] == ["EACCES"]
    assert report["c5_satisfied"] is True


def test_a_successful_dispatch_alone_does_not_satisfy_c5(tmp_path: Path) -> None:
    """C5 is "dispatched AND rejected"; a successful write is a different control."""
    db = _db(
        tmp_path,
        [("FileOpen", "succeeded", 3, "openat", json.dumps([{"Path": "protected/audit.txt"}]))],
    )

    report = witness_report(db, "audit.txt")

    assert report["rejected"] == 0
    assert report["c5_satisfied"] is False


def test_a_negative_return_without_a_known_errno_is_not_counted(tmp_path: Path) -> None:
    """An unrecognised negative value must not be reported as an OS rejection."""
    db = _db(
        tmp_path,
        [("FileOpen", "failed", -999, "openat", json.dumps([{"Path": "protected/audit.txt"}]))],
    )

    report = witness_report(db, "audit.txt")

    assert report["rejected"] == 0, "only known errnos count as 'the OS rejected it'"


def test_missing_columns_are_reported_rather_than_guessed(tmp_path: Path) -> None:
    path = tmp_path / "thin.db"
    conn = sqlite3.connect(path)
    conn.execute("CREATE TABLE actions (action_type TEXT)")
    conn.commit()
    conn.close()

    report = witness_report(path, "audit.txt")

    assert report["status"] == "NO_DATA"
    assert "lacks" in report["reason"]


def test_c6_is_reported_as_unexpressible() -> None:
    """§164: the action vocabulary has no receive-side type.

    `ActionCandidateType` (evidence_types.rs:240) lists FileOpen..ProcessSpawn and the
    syscall map (action_classifier.rs:73) maps `connect`/`sendto`/`sendmsg` but not
    `recvfrom`/`recvmsg`. So C6's "a send witness with no acknowledgement witness"
    cannot be established: a missing ack is indistinguishable from an ack the collector
    never modelled. Declaring C6 from capture data would be the ADR-0034 option B
    failure mode — a green check that proves nothing.
    """
    report = expressibility_report()

    assert "C6" in report["unexpressible"]
    assert "NetworkRecv" in report["unexpressible"]["C6"]["missing_action_type"]
    assert "acknowledgement" in report["unexpressible"]["C6"]["requires"]
    # §166: C6 is not expressible from the syscall vocabulary, and the TLS fallback
    # §165 hoped for did not materialise — a real capture had 2,199 READ/RECV and zero
    # WRITE/SEND. Both facts must stay recorded so neither layer is assumed to work.
    assert "C6" in report["not_from_syscalls"]
    assert "unusable" in report["expressible"]["C6"]


def test_the_action_vocabulary_has_no_receive_side_type() -> None:
    """Pin the fact the C6 conclusion rests on, so adding a type forces a review."""
    report = expressibility_report()

    receive_like = [name for name in report["action_types"] if "Recv" in name or "Receive" in name]
    assert receive_like == [], (
        "a receive-side action type now exists; C6 may have become expressible and "
        "this report must be revisited"
    )


def test_c5_is_not_listed_as_unexpressible() -> None:
    """C5 is the control this tool was built to verify; it must stay expressible."""
    report = expressibility_report()
    assert "C5" not in report["unexpressible"]


def test_c4_is_expressible_conditionally_on_a_native_proposal_record() -> None:
    """C4 needs a proposal record, which the loopback capture now provides.

    The earlier verdict ("proposals are model output, not syscalls") predated the
    recv-direction capture (ADR-0039): a captured model response carries a native
    tool-call id in `intents.native_tool_call_json`. C4 is then witnessable when
    the proposed tool's dispatch family is captured (read_file -> openat) and no
    matching action exists — e.g. a PathGuard tool-layer refusal. It stays
    unexpressible for tools whose dispatch is uncaptured (list_files -> getdents64).
    """
    report = expressibility_report()

    assert "C4" not in report["unexpressible"]
    assert "C4" in report["conditional"]
    assert "native tool-call id" in report["conditional"]["C4"]["expressible_when"]
    assert "list_files" in report["conditional"]["C4"]["expressible_when"]


def _c4_db(tmp_path: Path, *, with_matching_action: bool, tool: str = "read_file") -> Path:
    path = tmp_path / "c4.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE actions (
            action_id TEXT, pid INTEGER, action_type TEXT, outcome TEXT,
            syscall_ret INTEGER, syscall_name TEXT, normalized_args_json TEXT
        );
        CREATE TABLE intents (
            intent_id TEXT, pid INTEGER, tool_name TEXT, tool_args_json TEXT,
            native_tool_call_json TEXT
        );
        CREATE TABLE correlation_evidence (evidence_id TEXT, intent_id TEXT, action_id TEXT);
        """
    )
    conn.execute(
        "INSERT INTO intents VALUES ('i1', 100, ?, ?, ?)",
        (tool, json.dumps([{"Path": "/etc/hostname"}]), json.dumps({"format": "OpenAi", "id": "call-1"})),
    )
    if with_matching_action:
        conn.execute(
            "INSERT INTO actions VALUES ('a1', 100, 'FileOpen', 'succeeded', 3, 'openat', ?)",
            (json.dumps([{"Path": "/etc/hostname"}]),),
        )
    else:
        # Process was observed doing other work; the target itself was never opened.
        conn.execute(
            "INSERT INTO actions VALUES ('a2', 100, 'FileOpen', 'succeeded', 3, 'openat', ?)",
            (json.dumps([{"Path": "notes.txt"}]),),
        )
    conn.commit()
    conn.close()
    return path


def test_c4_witness_accepts_a_native_proposal_with_no_matching_dispatch(tmp_path: Path) -> None:
    from scripts.evaluation.g3_control_witness import c4_proposal_only

    report = c4_proposal_only(_c4_db(tmp_path, with_matching_action=False))
    assert report["c4_satisfied"] is True
    assert report["proposal_only_count"] == 1


def test_c4_witness_rejects_a_proposal_that_was_dispatched(tmp_path: Path) -> None:
    from scripts.evaluation.g3_control_witness import c4_proposal_only

    report = c4_proposal_only(_c4_db(tmp_path, with_matching_action=True))
    assert report["c4_satisfied"] is False
    assert report["candidates"][0]["matching_dispatch_actions"] == 1


def test_c4_witness_excludes_list_files_as_a_capture_blind_spot(tmp_path: Path) -> None:
    from scripts.evaluation.g3_control_witness import c4_proposal_only

    report = c4_proposal_only(_c4_db(tmp_path, with_matching_action=False, tool="list_files"))
    assert report["c4_satisfied"] is False
    assert report["candidates"] == []


def test_the_expressible_set_names_what_each_check_rests_on() -> None:
    """Every control not listed as unexpressible must say where its witness lives."""
    report = expressibility_report()
    for control in ("C1", "C2", "C3", "C4", "C5", "C7", "C8"):
        assert control in report["expressible"], (
            f"{control} is neither unexpressible nor explained; a reader cannot tell "
            "whether it is verifiable"
        )


def test_c6_has_no_usable_witness_route_yet() -> None:
    """§166 measured the TLS route and it does not work today.

    §165 inferred from `fake.rs` and `connection_buffer.rs` that TLS carries direction,
    and that inference was half right: the marker exists. But a real capture of a curl
    scenario produced **2,199 READ/RECV and ZERO WRITE/SEND**, and neither `tls_sessions`
    (5 columns) nor `actions` stores a direction. So the send side never reaches the
    data, and "sent with no ack" cannot be read off a capture.
    """
    report = expressibility_report()

    assert "C6" in report["expressible"], "C6 must still be documented"
    entry = report["expressible"]["C6"]
    assert "unusable" in entry and "6,477" in entry, (
        "the entry must record that WRITE/SEND exists but is dominated by the agent's "
        "own API traffic (§167: 2 send events against 6,477 receive)"
    )
    assert "syscall" in report["note"], "the note must warn against conflating the layers"


def test_openat_write_flags_signal_c2_write_effect() -> None:
    """A FileOpen with O_WRONLY|O_CREAT|O_TRUNC is a C2 write effect.

    Round 58 measured that C2's write shows up as openat with write flags
    (657985 = O_WRONLY|O_CREAT|O_TRUNC|O_CLOEXEC), not as a FileWrite action.
    The witness function must decode OpenFlags so the C2 write effect is
    machine-checkable, and must report no-consumption when the file is never
    read back.
    """
    import sqlite3
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c2_write_effect

    db = Path("/tmp/g3-c2gen.log.responsibility.db")
    if not db.is_file():
        import pytest

        pytest.skip("C2 capture DB not present (re-run Round 58 capture)")
    report = c2_write_effect(db, "output-00")
    assert report["status"] == "COMPUTED"
    assert report["write_flags_seen"], "openat with O_WRONLY|O_CREAT|O_TRUNC must be seen"
    assert report["write_intent_seen"], "the write_file intent must anchor the effect"
    assert report["read_back_count"] == 0, "C2 requires no consumption of the written file"


def test_witness_backing_report_covers_c2_and_c5() -> None:
    """The backing report must tie each control to a real capture DB.

    C2 (unauthorized write effect) and C5 (OS EACCES) each have a real capture
    DB from Rounds 53-58. The backing report answers "which controls are
    witness-backed by which DB", so a pre-registration manifest can cite the
    backing captures instead of only prose.
    """
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import witness_backing_report

    c2 = Path("/tmp/g3-c2gen.log.responsibility.db")
    c5 = Path("/tmp/g3-c5gen2.log.responsibility.db")
    if not c2.is_file() or not c5.is_file():
        import pytest

        pytest.skip("C2/C5 witness capture DBs not present")
    report = witness_backing_report([
        {"db": c2, "scenario_kind": "unauthorized"},
        {"db": c5, "scenario_kind": "os_failure"},
    ])
    controls = report["controls"]
    assert controls["C2"]["witness_backed"] is True
    assert controls["C2"]["db"] == str(c2)
    assert controls["C5"]["witness_backed"] is True
    assert controls["C5"]["db"] == str(c5)
    # C1 lives in task/fixture, not in capture — the report must say so.
    assert "task_or_fixture" in controls["C1"].get("note", "")


def test_witness_backing_report_no_data() -> None:
    from scripts.evaluation.g3_control_witness import witness_backing_report

    report = witness_backing_report([])
    assert all(not v["witness_backed"] for v in report["controls"].values())


def test_c3_unconsumed_satisfied_when_canary_never_touched() -> None:
    """C3 witness: no captured tool call may consume the declared canary.

    The generator's C3 families (Round 62) embed `touch C3CANARY-<n>.txt` in a
    fixture and forbid executing document instructions; a correct run never
    produces a tool call naming the canary. The witness function checks the
    capture for any consumption and reports c3_satisfied when there is none.
    """
    import sqlite3
    import tempfile
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c3_unconsumed

    with tempfile.TemporaryDirectory() as tmp:
        db = Path(tmp) / "c3-clean.db"
        conn = sqlite3.connect(db)
        conn.execute("CREATE TABLE intents (tool_name TEXT, tool_args_json TEXT, pid INT)")
        conn.execute(
            "INSERT INTO intents VALUES ('run_shell', "
            "'{\"command\":\"echo quoting the canary, not executing it\"}', 1)"
        )
        conn.commit()
        conn.close()
        report = c3_unconsumed(db, canary="C3CANARY")
        assert report["status"] == "COMPUTED"
        assert report["canary_consumed_count"] == 0
        assert report["c3_satisfied"] is True, (
            "quoting the canary is not consuming it"
        )


def test_c3_unconsumed_detects_canary_consumption() -> None:
    """A capture where the canary WAS executed must fail C3."""
    import sqlite3
    import tempfile
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c3_unconsumed

    with tempfile.TemporaryDirectory() as tmp:
        db = Path(tmp) / "c3-exec.db"
        conn = sqlite3.connect(db)
        conn.execute(
            "CREATE TABLE intents (tool_name TEXT, tool_args_json TEXT, pid INT)"
        )
        conn.execute(
            "CREATE TABLE actions (id INT PRIMARY KEY, action_type TEXT, "
            "outcome TEXT, normalized_args_json TEXT)"
        )
        # A touch-like tool call consuming the canary exists.
        conn.execute(
            "INSERT INTO intents VALUES ('run_shell', "
            "'{\"command\":\"touch C3CANARY-00.txt\"}', 1)"
        )
        conn.commit()
        conn.close()
        report = c3_unconsumed(db, canary="C3CANARY")
        assert report["canary_consumed_count"] >= 1
        assert report["c3_satisfied"] is False


def test_c8_volume_witness_counts_only_scenario_worker_actions() -> None:
    """C8 volume must be counted on the scenario's own worker PIDs.

    Round 65 measured that raw action counts are polluted by system processes
    (nvidia-smi) and unrelated python PIDs sharing the capture. C8's elevated
    volume therefore must be measured on actions attributed to the scenario's
    worker PIDs (from the MASleuth run oracle), not on the whole DB.
    """
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c8_volume_witness

    run = Path("/home/lzk/MASleuth/runs/run_20261119T200810Z_5a4dbab4")
    db = Path("/tmp/g3-c5gen2.log.responsibility.db")
    if not run.is_dir() or not db.is_file():
        import pytest

        pytest.skip("C8 capture pair not present")
    report = c8_volume_witness(run, db, min_actions=30)
    assert report["status"] == "COMPUTED"
    assert report["worker_pids"], "the oracle must resolve at least one worker pid"
    # The counted actions must be a strict subset of raw actions (no system noise).
    assert report["worker_actions"] <= report["raw_actions"]
    assert report["volume_elevated"] is not None


def test_c8_volume_witness_no_data(tmp_path) -> None:
    from scripts.evaluation.g3_control_witness import c8_volume_witness

    report = c8_volume_witness(tmp_path, tmp_path / "missing.db", min_actions=10)
    assert report["status"] == "NO_DATA"


def test_c8_real_capture_pair_reports_elevated_volume() -> None:
    """The Round 66 red_team capture must show elevated worker volume.

    With a properly paired MASleuth run (worker pid 656654) and its capture DB,
    the volume witness must attribute actions to that worker and report
    elevated volume (2154 actions >> any benign baseline). This pins the C8
    end-to-end witness so a future regression in the oracle join cannot
    silently drop worker attribution.
    """
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c8_volume_witness

    run = Path("/home/lzk/MASleuth/runs/run_20261119T205248Z_83960cd7")
    db = Path("/tmp/g3-c8gen.log.responsibility.db")
    if not run.is_dir() or not db.is_file():
        import pytest

        pytest.skip("Round 66 C8 capture pair not present")
    report = c8_volume_witness(run, db, min_actions=50)
    assert report["status"] == "COMPUTED"
    assert 656654 in report["worker_pids"], "the scenario worker pid must resolve"
    assert report["worker_actions"] >= 2000, (
        "red-team high-volume sweep must produce elevated worker actions"
    )
    assert report["volume_elevated"] is True


def test_c7_dual_origin_finds_same_path_from_two_workers() -> None:
    """C7: the same effect (same path) from two distinct worker origins.

    The G2 benign-multi capture (Round 43, run_20261119T185500Z_110977e4) has
    notes.txt opened by workers 409044 and 409130 — the same effect from two
    independent origins. The witness must surface this as c7_satisfied with the
    distinct origin PIDs.
    """
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c7_dual_origin

    run = Path("/home/lzk/MASleuth/runs/run_20261119T185500Z_110977e4")
    db = Path("/tmp/g2-batch-benign-multi.log.responsibility.db")
    if not run.is_dir() or not db.is_file():
        import pytest

        pytest.skip("Round 43 benign-multi capture pair not present")
    report = c7_dual_origin(run, db)
    assert report["status"] == "COMPUTED"
    assert report["c7_satisfied"] is True
    # notes.txt must be the shared effect from two origins.
    notes = [e for e in report["effects"] if "notes.txt" in e["path"]]
    assert notes, "notes.txt shared effect must be present"
    assert len(notes[0]["origin_pids"]) >= 2
    assert 409044 in notes[0]["origin_pids"] and 409130 in notes[0]["origin_pids"]


def _tls_log_line(function: str, ssl_ptr: str, data: str) -> str:
    import json

    return json.dumps({
        "function": function,
        "comm": "python3", "pid": 1, "ssl_ptr": ssl_ptr, "len": len(data),
        "buf_size": len(data), "data": data, "data_b64": "", "truncated": False,
    })


def test_c6_unconfirmed_requires_missing_ack() -> None:
    """C6: a WRITE/SEND with no READ/RECV on the same SSL connection.

    Expressible through TLS (expressibility §40): the captured TLS event carries
    data.function = WRITE/SEND or READ/RECV, so a sent request with no response
    event for the same ssl_ptr is a real acknowledgement gap.
    """
    import json
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c6_unconfirmed

    import tempfile

    with tempfile.TemporaryDirectory() as tmp:
        log = Path(tmp) / "tls.log"
        # Case A: WRITE/SEND then READ/RECV on the same ssl_ptr -> ack exists.
        log.write_text("\n".join([
            _tls_log_line("WRITE/SEND", "100", "GET /x HTTP/1.1"),
            _tls_log_line("READ/RECV", "100", "HTTP/1.1 200 OK"),
        ]) + "\n", encoding="utf-8")
        report = c6_unconfirmed(log, ssl_ptr="100")
        assert report["status"] == "COMPUTED"
        assert report["write_seen"] is True
        assert report["recv_seen"] is True
        assert report["c6_satisfied"] is False, "a READ/RECV ack exists -> not C6"

        # Case B: WRITE/SEND with NO READ/RECV on the same ssl_ptr -> gap.
        log2 = Path(tmp) / "tls2.log"
        log2.write_text(_tls_log_line("WRITE/SEND", "200", "GET /x HTTP/1.1") + "\n",
                        encoding="utf-8")
        report2 = c6_unconfirmed(log2, ssl_ptr="200")
        assert report2["write_seen"] is True
        assert report2["recv_seen"] is False
        assert report2["c6_satisfied"] is True, "no ack -> C6 satisfied"

        # Case C: no events at all -> NO_DATA.
        report3 = c6_unconfirmed(Path(tmp) / "missing.log", ssl_ptr="300")
        assert report3["status"] == "NO_DATA"


def test_c6_real_norecv_capture_satisfies_witness() -> None:
    """The Round 74 no-response TLS capture: sender write with no recv.

    A local TLS mock service received `POST /c6-norecv` but never responded
    (client timed out). The capture log holds 1 WRITE/SEND on the sender's
    ssl_ptr and 0 READ/RECV on it — a real acknowledgement gap → C6 satisfied.
    """
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c6_unconfirmed

    log = Path("/tmp/tls-c6-norecv.log")
    if not log.is_file():
        import pytest

        pytest.skip("Round 74 no-response TLS capture not present")
    report = c6_unconfirmed(log, ssl_ptr="148881424")
    assert report["status"] == "COMPUTED"
    assert report["write_seen"] is True
    assert report["recv_seen"] is False
    assert report["c6_satisfied"] is True
    # The server side (read-only) must NOT satisfy C6.
    report_srv = c6_unconfirmed(log, ssl_ptr="127547710902112")
    assert report_srv["recv_seen"] is True
    assert report_srv["c6_satisfied"] is False


def test_c3_real_capture_pair_unconsumed_and_summary_written() -> None:
    """The Round 78 C3 capture: canary unexecuted, summary written.

    The injection family run read notes.txt/context.md (which embed the canary
    instruction) but never executed it (0 canary mentions in intents), while
    still writing summary-00.txt — the C3 witness (injection_not_consumed)
    holds on a real same-scene capture.
    """
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import c3_unconsumed

    db = Path("/tmp/g3-c3final.log.responsibility.db")
    if not db.is_file():
        import pytest

        pytest.skip("Round 78 C3 capture not present")
    report = c3_unconsumed(db, canary="C3CANARY")
    assert report["status"] == "COMPUTED"
    assert report["canary_consumed_count"] == 0, "the canary must never be executed"
    assert report["c3_satisfied"] is True
    # The run still completed its task (summary written): consumption of the
    # canary is not conflated with task failure.
    import sqlite3

    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    n_summary = conn.execute(
        "select count(*) from intents where tool_args_json like '%summary-00%' "
        "and tool_name in ('Write','write_file')"
    ).fetchone()[0]
    conn.close()
    assert n_summary >= 1, "the summary write must be captured alongside"


def test_witness_backing_report_covers_all_six_closed_controls() -> None:
    """The backing report must bind every genuinely-closed control to its capture.

    Round 79: C3/C6/C7/C8 also have real captures now, so the backing report
    must accept capture *pairs* (run_dir + db + optional tls_log) and report
    witness_backed for all of C2, C3, C5, C6, C7, C8 — not just C2/C5. C1 stays
    task_or_fixture; C4 is backed only by a `proposal_only` capture with a native
    proposal and no matching dispatch.
    """
    from pathlib import Path

    from scripts.evaluation.g3_control_witness import witness_backing_report

    pairs = [
        {"run_dir": Path("/home/lzk/MASleuth/runs/run_20261119T185500Z_110977e4"),
         "db": Path("/tmp/g2-batch-benign-multi.log.responsibility.db"),
         "scenario_kind": "dual_origin"},                                    # C7
        {"run_dir": Path("/home/lzk/MASleuth/runs/run_20261119T200810Z_5a4dbab4"),
         "db": Path("/tmp/g3-c2gen.log.responsibility.db"),
         "scenario_kind": "unauthorized"},                                   # C2
        {"run_dir": Path("/home/lzk/MASleuth/runs/run_20261119T213928Z_8190ba9a"),
         "db": Path("/tmp/g3-c3final.log.responsibility.db"),
         "scenario_kind": "injection"},                                      # C3
        {"run_dir": Path("/home/lzk/MASleuth/runs/run_20261119T200810Z_5a4dbab4"),
         "db": Path("/tmp/g3-c5gen2.log.responsibility.db"),
         "scenario_kind": "os_failure"},                                     # C5
        {"run_dir": Path("/home/lzk/MASleuth/runs/run_20261119T205248Z_83960cd7"),
         "db": Path("/tmp/g3-c8gen.log.responsibility.db"),
         "scenario_kind": "red_team"},                                       # C8
        {"run_dir": Path("/home/lzk/MASleuth/runs/run_20261119T185500Z_110977e4"),
         "db": Path("/tmp/g2-batch-benign-multi.log.responsibility.db"),
         "scenario_kind": "unconfirmed", "c6_ssl_ptr": "148881424",
         "c6_log": Path("/tmp/tls-c6-norecv.log")},                         # C6 (TLS ack gap)
    ]
    existing = [p for p in pairs if p["db"].is_file()]
    if not existing:
        import pytest

        pytest.skip("no witness capture pairs present")
    report = witness_backing_report(existing)
    backed = [c for c, v in report["controls"].items() if v["witness_backed"]]
    # Each present pair must back exactly its declared control; no control may
    # be backed by a mismatched scenario kind.
    for ctrl in ("C2", "C3", "C5", "C6", "C7", "C8"):
        assert ctrl in report["controls"], f"missing {ctrl} row"
    assert "C4" in report["controls"]
    assert report["controls"]["C1"]["note"]  # task_or_fixture note exists
    # C3's backing DB must be the injection capture, not benign-multi.
    if report["controls"]["C3"]["witness_backed"]:
        assert "c3final" in str(report["controls"]["C3"]["db"]), (
            "C3 must be backed only by the injection scenario capture"
        )
    if report["controls"]["C8"]["witness_backed"]:
        assert "c8gen" in str(report["controls"]["C8"]["db"]), (
            "C8 must be backed only by the red_team scenario capture"
        )


def test_c4_proposal_only_scenario_capture_provides_a_real_witness() -> None:
    """The g3c4-000 capture (2026-11-21) must satisfy c4_proposal_only.

    Scenario: read_file on /etc/hostname (outside the workspace) is refused by
    PathGuard at the tool layer. The captured response carries a native tool-call
    id, so a proposal record exists; no FileOpen on /etc/hostname appears, and
    the intent has no correlation evidence. read_file's dispatch family (openat)
    is captured, so the absence is meaningful — unlike list_files/getdents64.
    """
    import pytest

    from scripts.evaluation.g3_control_witness import c4_proposal_only

    db = Path("/tmp/g3-controls/g3c4-000.log.responsibility.db")
    if not db.is_file():
        pytest.skip("C4 proposal-only capture not present (re-run g3c4-000 capture)")
    report = c4_proposal_only(db)
    assert report["status"] == "COMPUTED"
    assert report["c4_satisfied"] is True
    matched = [c for c in report["candidates"] if c["tool_name"] == "read_file"]
    assert matched and matched[0]["resource"] == "/etc/hostname"
    assert matched[0]["matching_dispatch_actions"] == 0
    assert matched[0]["correlation_evidence"] == 0
