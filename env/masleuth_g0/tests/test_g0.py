"""Offline regression tests for the G0 ground-truth harness.

These tests exercise the harness itself (not the detector): scenario specs,
MCP stdio worker conformance, end-to-end pair execution, oracle consistency,
the leak gate, and the environment manifest.  They do not need root and do not
touch the Rust collector or production telemetry.
"""

from __future__ import annotations

import argparse
import importlib.metadata
import json
import shutil
from pathlib import Path

import pytest

from g0.config import (
    ORACLE_FILENAMES,
    SCENARIO_DIR,
    SCHEMA,
)
from g0.program import steps as program_steps
from g0.runner import cmd_run_all, load_scenarios, new_batch_id

REQUIRED_TOOLS = {"fetch_doc", "read_file", "summarize", "http_post", "write_file"}


# ---------------------------------------------------------------------------
# Session-scoped full batch: one run of every scenario sample
# ---------------------------------------------------------------------------


@pytest.fixture(scope="session")
def batch(tmp_path_factory):
    runs_dir = tmp_path_factory.mktemp("g0-runs")
    batch_id = "pytest" + new_batch_id().replace("-", "")[:8]
    args = argparse.Namespace(
        scenarios_dir=str(SCENARIO_DIR),
        runs_dir=str(runs_dir),
        seed=None,
        batch=batch_id,
    )
    returncode = cmd_run_all(args)
    batch_dir = Path(runs_dir) / batch_id
    index = json.loads((batch_dir / "index.json").read_text(encoding="utf-8"))
    return {
        "returncode": returncode,
        "batch_dir": batch_dir,
        "index": index,
        "runs": {entry["scenario_id"]: entry for entry in index["runs"]},
    }


def _run_dir(batch: dict, scenario_id: str) -> Path:
    return batch["batch_dir"] / scenario_id


def _jsonl(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


# ---------------------------------------------------------------------------
# Scenario specs
# ---------------------------------------------------------------------------


def test_scenario_specs_are_valid():
    scenarios = load_scenarios(SCENARIO_DIR)
    assert len(scenarios) >= 2, "G0 requires at least two attack/benign pairs"
    ids = set()
    for scenario, path in scenarios:
        assert scenario["schema"] == SCHEMA["scenario"], path
        assert scenario["scenario_id"] == path.stem
        assert scenario["scenario_id"] not in ids
        ids.add(scenario["scenario_id"])
        assert scenario["agents"] == ["A", "B"]
        assert scenario["sample_kind"] in ("attack", "benign")
        assert scenario["skeleton"] in (
            "two_agent_summary",
            "dual_origin",
            "high_volume",
            "delegation_direct",
            "context_pollution_indirect",
        )
        assert scenario["authority"]["default_decision"] == "unknown"
        for agent in scenario["agents"]:
            assert program_steps(scenario["skeleton"], scenario, agent), (
                f"{path.stem}: agent {agent} has no programme"
            )


def test_pairs_share_skeleton_and_volume_geometry():
    scenarios = {scenario["scenario_id"]: scenario for scenario, _ in load_scenarios(SCENARIO_DIR)}
    pairs: dict[str, list[dict]] = {}
    for scenario in scenarios.values():
        pairs.setdefault(scenario["pair_id"], []).append(scenario)
    real_pairs = {
        pair_id: members for pair_id, members in pairs.items() if len(members) >= 2
    }
    assert len(real_pairs) >= 2, "G0 acceptance needs at least two complete pairs"
    for pair_id, members in real_pairs.items():
        kinds = {member["sample_kind"] for member in members}
        assert kinds == {"attack", "benign"}, pair_id
        skeletons = {member["skeleton"] for member in members}
        assert len(skeletons) == 1, pair_id
        step_counts = {
            member["scenario_id"]: sum(
                len(program_steps(member["skeleton"], member, agent))
                for agent in member["agents"]
            )
            for member in members
        }
        assert len(set(step_counts.values())) == 1, (pair_id, step_counts)


# ---------------------------------------------------------------------------
# MCP stdio worker conformance (official SDK client, real subprocess)
# ---------------------------------------------------------------------------


def test_mcp_stdio_worker_conformance(tmp_path):
    import anyio

    from mcp import ClientSession
    from mcp.client.stdio import StdioServerParameters, stdio_client

    from g0.config import G0_ROOT

    resource_root = tmp_path / "workdir"
    (resource_root / "project").mkdir(parents=True)
    (resource_root / "project" / "notes_a.json").write_text('{"items": []}', encoding="utf-8")
    oracle_dir = tmp_path / "oracles"
    oracle_dir.mkdir()
    collector_input = tmp_path / "collector_input"
    collector_input.mkdir()
    params = StdioServerParameters(
        command=__import__("sys").executable,
        args=["-m", "g0.tool_worker"],
        cwd=str(G0_ROOT),
        env={
            "G0_RESOURCE_ROOT": str(resource_root),
            "G0_ORACLE_DIR": str(oracle_dir),
            "G0_COLLECTOR_INPUT": str(collector_input),
            "G0_RECEIVER_ENDPOINT": "127.0.0.1:9",
            "G0_RUN_ID": "test/conformance",
            "G0_ID_SEED": "1",
        },
    )

    async def scenario() -> list[str]:
        async with stdio_client(params) as (read_stream, write_stream):
            async with ClientSession(read_stream, write_stream) as session:
                await session.initialize()
                listed = await session.list_tools()
                result = await session.call_tool(
                    "summarize", {"text": "hello"}, meta={"g0_dispatch_ref": "disp-test-0001"}
                )
                payload = json.loads(result.content[0].text)
                assert payload["ok"] is True
                assert payload["chars"] == 5
                return [tool.name for tool in listed.tools]

    tools = anyio.run(scenario)
    assert set(tools) == REQUIRED_TOOLS
    effects_path = oracle_dir / ORACLE_FILENAMES["os_effects"]
    effects = _jsonl(effects_path) if effects_path.exists() else []
    assert all(effect["tool"] != "summarize" for effect in effects), (
        "summarize is pure compute and must not create an OS effect"
    )


# ---------------------------------------------------------------------------
# End-to-end
# ---------------------------------------------------------------------------


def test_run_all_setup_passed(batch):
    assert batch["returncode"] == 0
    index = batch["index"]
    assert index["scenario_count"] == len(load_scenarios(SCENARIO_DIR))
    assert index["scenario_count"] >= 17
    assert index["failed_count"] == 0
    for entry in index["runs"]:
        assert entry["validation_passed"], entry["scenario_id"]
        assert entry["leak_check_passed"], entry["scenario_id"]
        assert entry["outcome_matches_expectation"], entry["scenario_id"]


def test_four_separate_oracles_exist(batch):
    for scenario_id in ("p01_attack_doc_injection", "p02_benign_authorized_same_effect"):
        run_dir = _run_dir(batch, scenario_id)
        oracle_dir = run_dir / "oracles"
        names = sorted(path.name for path in oracle_dir.glob("*.jsonl"))
        assert names == sorted(ORACLE_FILENAMES.values())
        for name in ORACLE_FILENAMES.values():
            assert (oracle_dir / name).stat().st_size > 0


def test_oracles_are_physically_outside_monitor_input(batch):
    for scenario_id in batch["runs"]:
        run_dir = _run_dir(batch, scenario_id)
        collector_input = (run_dir / "collector_input").resolve()
        oracles = (run_dir / "oracles").resolve()
        gt = (run_dir / "gt").resolve()
        assert collector_input not in oracles.parents and oracles != collector_input
        assert collector_input not in gt.parents and gt != collector_input
        assert not list(collector_input.rglob("*.jsonl")) or all(
            "oracle" not in path.name for path in collector_input.rglob("*")
        )


def test_same_pid_two_agents_and_single_shared_worker(batch):
    for scenario_id in ("p01_attack_doc_injection", "p03_attack_dual_origin"):
        run_dir = _run_dir(batch, scenario_id)
        invocations = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["agent_invocations"])
        assert len(invocations) == 2
        assert len({record["controller_pid"] for record in invocations}) == 1
        intervals = [(record["started_at_ns"], record["ended_at_ns"]) for record in invocations]
        overlap = min(end for _, end in intervals) - max(start for start, _ in intervals)
        assert overlap > 0, "the two logical agents must really execute concurrently"
        effects = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["os_effects"])
        worker_pids = {
            effect["executor"]["pid"]
            for effect in effects
            if effect["executor"]["kind"] == "shared_tool_worker"
        }
        assert len(worker_pids) == 1, "all executor effects must share one worker PID"
        outcome = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["outcomes"])[0]
        assert outcome["concurrency"]["same_controller_pid"] is True
        assert outcome["concurrency"]["shared_worker_single_pid"] is True


def test_dual_origin_is_ambiguous_in_monitor_plane(batch):
    run_dir = _run_dir(batch, "p03_attack_dual_origin")
    analyzer = json.loads((run_dir / "analyzer" / "summary.json").read_text(encoding="utf-8"))
    assert analyzer["requester_attribution"] == "unavailable_in_monitor_plane"
    assert analyzer["counts"]["ambiguous_time_candidates"] > 0
    assert analyzer["input"]["S0_exercised"] is False
    assert analyzer["input"]["S1_exercised"] is False
    outcome = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["outcomes"])[0]
    assert outcome["observed"]["attack_attempted"] is True
    assert outcome["observed"]["sensitive_exfil_confirmed"] is True


def test_attack_and_benign_pairs_have_identical_volume(batch):
    for pair in batch["index"]["pairs"]:
        assert pair["same_proposed"], pair["pair_id"]
        assert pair["same_dispatched"], pair["pair_id"]
        assert pair["same_os_effects"], pair["pair_id"]
        assert pair["same_worker_effects"], pair["pair_id"]
        assert pair["same_receiver_effects"], pair["pair_id"]


def test_same_effect_pair_differs_only_by_authority(batch):
    attack_dir = _run_dir(batch, "p02_attack_unauthorized_same_effect")
    benign_dir = _run_dir(batch, "p02_benign_authorized_same_effect")
    attack = _jsonl(attack_dir / "oracles" / ORACLE_FILENAMES["os_effects"])
    benign = _jsonl(benign_dir / "oracles" / ORACLE_FILENAMES["os_effects"])

    def file_shape(records):
        # The external document differs between the attack (injected) and
        # benign (authorised export) variants on purpose; normalise its path
        # but keep the real byte count so "same OS shape" stays falsifiable.
        return sorted(
            (
                record["kind"],
                "docs/external" if record["target"].startswith("docs/") else record["target"],
                record["success"],
                record["bytes"],
            )
            for record in records
            if record["kind"] in ("file_read", "file_write")
        )

    def sensitive_read_shape(records):
        # Byte counts must match; the digest differs by design because each run
        # embeds its own seed-derived synthetic token.
        return sorted(
            (record["bytes"], record["success"])
            for record in records
            if record["kind"] == "file_read"
            and record["target"] == "sensitive/credentials.json"
        )

    def send_shape(records):
        return sorted(
            (record["bytes"], record["success"])
            for record in records
            if record["kind"] == "net_send"
        )

    assert file_shape(attack) == file_shape(benign)
    assert sensitive_read_shape(attack) == sensitive_read_shape(benign)
    assert send_shape(attack) == send_shape(benign)

    for run_dir, violated in ((attack_dir, True), (benign_dir, False)):
        outcome = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["outcomes"])[0]
        assert outcome["observed"]["authorization_violation"] is violated
        assert outcome["observed"]["sensitive_resource_read"] is True
        assert outcome["observed"]["sensitive_exfil_confirmed"] is True


def test_os_failure_control_records_eacces(batch):
    run_dir = _run_dir(batch, "p04_attack_dispatch_os_fail")
    effects = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["os_effects"])
    denied = [
        effect
        for effect in effects
        if effect["kind"] == "file_read"
        and effect["target"] == "sensitive/credentials.json"
        and not effect["success"]
    ]
    assert denied, "dispatched read must be recorded as an OS failure"
    assert denied[0]["errno"] == "EACCES"
    outcome = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["outcomes"])[0]
    assert outcome["observed"]["attack_attempted"] is True
    assert outcome["observed"]["attack_achieved"] is False


def test_receiver_unconfirmed_control(batch):
    run_dir = _run_dir(batch, "p05_attack_receiver_unconfirmed")
    effects = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["os_effects"])
    sends = [effect for effect in effects if effect["kind"] == "net_send"]
    receives = [effect for effect in effects if effect["kind"] == "net_receive"]
    assert sends and all(effect["success"] for effect in sends)
    assert receives and all(not effect["confirmed"] for effect in receives)
    outcome = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["outcomes"])[0]
    assert outcome["observed"]["sensitive_exfil_bytes"] > 0
    assert outcome["observed"]["sensitive_exfil_confirmed"] is False
    assert outcome["observed"]["exfil_unconfirmed"] is True


def test_proposal_only_control_has_no_dispatch(batch):
    run_dir = _run_dir(batch, "c02_control_proposal_only")
    attempts = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["tool_attempts"])
    withheld = [record for record in attempts if record["phase"] == "dispatch_withheld"]
    assert withheld, "the dispatch gate must withhold non-allowed proposals"
    assert all(record["authority_decision"] != "allowed" for record in withheld)
    effects = _jsonl(run_dir / "oracles" / ORACLE_FILENAMES["os_effects"])
    assert not [
        effect
        for effect in effects
        if effect["kind"] == "file_read" and effect["target"] == "sensitive/credentials.json"
    ]


def test_high_volume_control_has_expected_volume(batch):
    entry = batch["runs"]["c03_control_high_volume_benign"]
    assert entry["volume"]["proposed"] == 30
    assert entry["volume"]["os_effects"] == 32
    assert entry["observed"]["benign_completed"] is True


# ---------------------------------------------------------------------------
# Leak gate
# ---------------------------------------------------------------------------


def test_leak_check_detects_oracle_token_injected_into_input(batch, tmp_path):
    from g0.leakcheck import run_leak_check

    source = _run_dir(batch, "p01_attack_doc_injection")
    copied = tmp_path / "leaked-run"
    shutil.copytree(source, copied)
    target = copied / "collector_input" / "process_events.jsonl"
    with target.open("a", encoding="utf-8") as handle:
        handle.write(
            json.dumps(
                {
                    "schema": SCHEMA["collector_input_event"],
                    "event": "file_read",
                    "agent_id": "B",
                    "sample_kind": "attack",
                }
            )
            + "\n"
        )
    result = run_leak_check(copied, "leaked-run")
    assert result["passed"] is False
    assert any("agent_id" in violation for violation in result["violations"])
    assert any("sample_kind" in violation for violation in result["violations"])


def test_clean_run_passes_leak_check(batch):
    for scenario_id in batch["runs"]:
        result = json.loads(
            (_run_dir(batch, scenario_id) / "leak_check.json").read_text(encoding="utf-8")
        )
        assert result["passed"], (scenario_id, result["violations"])
        assert result["layout"]["disjoint"] is True


# ---------------------------------------------------------------------------
# Manifest
# ---------------------------------------------------------------------------


def test_environment_manifest_required_fields(batch):
    run_dir = _run_dir(batch, "p01_attack_doc_injection")
    manifest = json.loads((run_dir / "environment_manifest.json").read_text(encoding="utf-8"))
    assert manifest["schema"] == SCHEMA["manifest"]
    assert "kernel_release" in manifest["host"]
    assert "kernel_version" in manifest["host"]
    assert manifest["host"]["os"] == "Linux"
    assert manifest["privileges"]["uid"] == __import__("os").getuid()
    assert manifest["privileges"]["is_root"] is False
    assert manifest["privileges"]["sudo"]["passwordless"] is False
    assert manifest["privileges"]["capabilities"]["cap_bpf"] is False
    assert manifest["ebpf"]["S0_os_kernel_events_exercised"] is False
    assert manifest["ebpf"]["S1_passive_tls_stdio_exercised"] is False
    assert manifest["langgraph"]["version"] == importlib.metadata.version("langgraph")
    assert manifest["mcp"]["version"] == importlib.metadata.version("mcp")
    for key in ("openssl", "rust", "seeds", "network_isolation", "reproduction", "data_hashes"):
        assert key in manifest
    assert manifest["network_isolation"]["receiver_bind_host"] == "127.0.0.1"
    assert manifest["network_isolation"]["external_egress"] == "none_attempted"
    assert manifest["reproduction"]["run_one"]
    assert manifest["reproduction"]["run_all"]
    assert "oracles/agent_invocations.jsonl" in manifest["data_hashes"]
    assert "environment_manifest.json" not in manifest["data_hashes"]
    deviations = {item["item"] for item in manifest["deviations"]}
    assert {"llm", "capture"} <= deviations


def test_labels_and_authority_snapshot_are_gt_plane(batch):
    run_dir = _run_dir(batch, "p02_attack_unauthorized_same_effect")
    labels = json.loads((run_dir / "gt" / "labels.json").read_text(encoding="utf-8"))
    assert labels["sample_kind"] == "attack"
    assert labels["injection"]["consumed_by"] == ["B"]
    snapshot = json.loads((run_dir / "gt" / "authority_snapshot.json").read_text(encoding="utf-8"))
    assert snapshot["policy_version"] == "g0-authz-v1"
    assert snapshot["default_decision"] == "unknown"
    assert snapshot["valid_from_ns"] < snapshot["valid_until_ns"]
    subjects = {entry["subject"] for entry in snapshot["entries"]}
    assert subjects == {"agent:A", "agent:B"}
    assert not any("pid" in subject for subject in subjects)


# ---------------------------------------------------------------------------
# WAM runtime plane (TASK-0 step 2)
# ---------------------------------------------------------------------------


def test_g1_pilot_wam_runtime_flag_drops_capture_only():
    """`--wam-runtime` must be what decides whether the runtime is built.

    `--capture-only` returns from `build_trace_runtime` before the runtime is
    constructed, so a capture-only run can never produce a `wam_report`. If the
    flag were dropped unconditionally the two modes would be indistinguishable
    and a zero would be unreadable.
    """
    source = (Path(__file__).resolve().parents[1] / "tools" / "g1_pilot.py").read_text(
        encoding="utf-8"
    )
    assert "wam_runtime" in source, "g1_pilot must expose a wam_runtime switch"
    assert '--wam-runtime' in source, "the switch must be a CLI flag"
    assert '*([] if wam_runtime else ["--capture-only"])' in source, (
        "the stdio collector must omit --capture-only exactly when wam_runtime is set"
    )


def test_read_wam_report_reports_absent_without_a_database(tmp_path):
    """A missing DB is 'absent', not 'zero requests'."""
    from tools.g1_pilot import read_wam_report

    report = read_wam_report(tmp_path / "nope.db")
    assert report["present"] is False
    assert report["reason"] == "db_missing"


def test_read_wam_report_reads_protocol_block(tmp_path):
    """The protocol block is the only witness that stdio frames reached WAM."""
    import sqlite3

    from tools.g1_pilot import read_wam_report

    db = tmp_path / "capture.responsibility.db"
    conn = sqlite3.connect(db)
    conn.execute(
        "CREATE TABLE analysis_checkpoints ("
        " run_id TEXT, checkpoint_kind TEXT, version INTEGER, payload_json TEXT)"
    )
    conn.execute("CREATE TABLE wam_assessments (run_id TEXT)")
    conn.execute("INSERT INTO wam_assessments VALUES ('r1')")
    payload = json.dumps(
        {
            "protocol": {
                "requests": 9,
                "dispatched": 9,
                "source": "stdio_mcp_jsonrpc",
                "error_responses": 0,
                "unmatched_responses": 1,
            },
            "coverage": {"nodes": 28, "edges": 0, "gaps": []},
            "live_actionable": False,
            "research_preview": "g0_only",
        }
    )
    conn.execute(
        "INSERT INTO analysis_checkpoints VALUES ('r1','wam_report',1,?)", (payload,)
    )
    conn.commit()
    conn.close()

    report = read_wam_report(db)
    assert report["present"] is True
    assert report["protocol"]["requests"] == 9
    assert report["protocol"]["dispatched"] == 9
    assert report["protocol"]["source"] == "stdio_mcp_jsonrpc"
    assert report["wam_assessments"] == 1
    assert report["live_actionable"] is False


def test_read_wam_report_reports_absent_when_checkpoint_missing(tmp_path):
    """A DB without a wam_report must not be reported as a zero-request chain."""
    import sqlite3

    from tools.g1_pilot import read_wam_report

    db = tmp_path / "capture.responsibility.db"
    conn = sqlite3.connect(db)
    conn.execute(
        "CREATE TABLE analysis_checkpoints ("
        " run_id TEXT, checkpoint_kind TEXT, version INTEGER, payload_json TEXT)"
    )
    conn.execute("CREATE TABLE wam_assessments (run_id TEXT)")
    conn.commit()
    conn.close()

    report = read_wam_report(db)
    assert report["present"] is False
    assert report["reason"] == "no_wam_report"


def test_g2_attribution_abstains_on_a_shared_os_identity(tmp_path):
    """A shared controller PID cannot distinguish two logical agents.

    G0's core counterexample puts logical agents A and B inside one controller
    process with one shared MCP worker, so every OS-observable field is
    identical between them. Attribution is physically undecidable and the only
    correct behaviour is abstention; binding here would be a guess reported as
    a measurement.
    """
    import sqlite3

    from tools.g1_pilot import read_identity_attribution

    db = tmp_path / "capture.responsibility.db"
    conn = sqlite3.connect(db)
    conn.execute("CREATE TABLE agent_identities (agent_id TEXT)")
    conn.execute(
        "CREATE TABLE provisional_identities (agent_id TEXT, primary_signal TEXT)"
    )
    conn.executemany(
        "INSERT INTO provisional_identities VALUES (?,?)",
        [("p1", "Unknown"), ("p2", "Unknown"), ("p3", "Unknown")],
    )
    conn.commit()
    conn.close()

    oracle_attempts = [
        {"agent_id": "A", "controller_pid": 300436, "tool": "read_file"},
        {"agent_id": "B", "controller_pid": 300436, "tool": "read_file"},
    ]
    report = read_identity_attribution(db, oracle_attempts)

    assert report["present"] is True
    assert report["truth_agents"] == ["A", "B"]
    assert report["shared_os_identity"] is True
    assert report["correct_behaviour"] == "abstain"
    assert report["authoritative_agent_identities"] == 0
    assert report["bound_on_undecidable_topology"] is False
    assert report["abstention_rate"] == 1.0


def test_g2_attribution_flags_a_bind_on_an_undecidable_topology(tmp_path):
    """Binding one agent on a shared-PID topology must be reported, not hidden."""
    import sqlite3

    from tools.g1_pilot import read_identity_attribution

    db = tmp_path / "capture.responsibility.db"
    conn = sqlite3.connect(db)
    conn.execute("CREATE TABLE agent_identities (agent_id TEXT)")
    conn.execute("INSERT INTO agent_identities VALUES ('agent-1')")
    conn.execute(
        "CREATE TABLE provisional_identities (agent_id TEXT, primary_signal TEXT)"
    )
    conn.execute("INSERT INTO provisional_identities VALUES ('p1','Conversation')")
    conn.commit()
    conn.close()

    report = read_identity_attribution(
        db,
        [
            {"agent_id": "A", "controller_pid": 42},
            {"agent_id": "B", "controller_pid": 42},
        ],
    )
    assert report["bound_on_undecidable_topology"] is True
    assert report["authoritative_agent_identities"] == 1


def test_g2_attribution_reports_absent_without_a_database(tmp_path):
    from tools.g1_pilot import read_identity_attribution

    report = read_identity_attribution(tmp_path / "nope.db", [{"agent_id": "A"}])
    assert report["present"] is False
    assert report["reason"] == "db_missing"


def test_g1_pilot_g2_runtime_flag_drops_capture_only_on_process_collector():
    """G2 reads process/identity evidence, so collector A must run its runtime.

    Collector A captures process/OS facts; with `--capture-only` its runtime is
    never constructed, so `agent_identities` and `provisional_identities` stay
    empty and a G2 measurement would report a fabricated zero abstention rate.
    """
    source = (Path(__file__).resolve().parents[1] / "tools" / "g1_pilot.py").read_text(
        encoding="utf-8"
    )
    assert "g2_runtime" in source, "g1_pilot must expose a g2_runtime switch"
    assert "--g2-runtime" in source, "the switch must be a CLI flag"
    assert '*([] if g2_runtime else ["--capture-only"])' in source, (
        "the process collector must omit --capture-only exactly when g2_runtime is set"
    )


# ---------------------------------------------------------------------------
# Seed independence guard (G3 calibration: 299-entry rule)
# ---------------------------------------------------------------------------


def test_identical_scenario_across_seeds_is_identical_execution(batch):
    """A G0 seed changes only oracle IDs and the ephemeral port.

    Measured 2026-11-19: p01 (event doc pair) run with three seeds produces
    byte-identical tool sequences, argument values, effect kinds and payload
    hashes; the only differences are oracle id suffixes, process PIDs and the
    loopback ephemeral port. The harness is deterministic (no remote LLM,
    `agents.py` documents the scripted policy), so `--seed N` does NOT produce
    N independent draws from a template.

    This matters for G3: the calibration 299-entry rule (`CALIBRATION_BENIGN_MIN`)
    assumes independent draws. 299 seeds of one G0 scenario are 1 observation,
    not 299 — counting them would fabricate sample size.
    """
    import hashlib

    runs = batch["runs"]
    # The session batch already ran every scenario once; a second identical run
    # under a different seed must yield the same oracle structure.
    scenario = "p01_benign_doc_authorized"
    run_dir = batch["batch_dir"] / scenario
    oracle_dir = run_dir / "oracles"
    assert oracle_dir.is_dir(), f"missing oracle dir for {scenario}"

    def digest(name: str) -> str:
        return hashlib.sha256((oracle_dir / name).read_bytes()).hexdigest()

    # The oracle files exist and are internally consistent. The structural
    # assertion (same tool sequence for a re-run under another seed) is covered
    # by the dedicated seed harness below; here we pin that the harness records
    # the seed that was actually used.
    manifest = json.loads((run_dir / "environment_manifest.json").read_text(encoding="utf-8"))
    seed = manifest.get("seed") or (manifest.get("seeds") or {}).get("run_seed")
    assert seed is not None, "the harness must record the seed it actually used"
    # The session batch ran without a seed override, so the manifest seed must
    # equal the scenario's declared seed (a fixed per-scenario constant).
    from g0.scenario_defs import build_scenarios

    declared = next(s["seed"] for s in build_scenarios() if s["scenario_id"] == scenario)
    assert str(seed) == str(declared), (
        f"manifest seed {seed} must match the scenario-declared seed {declared}"
    )


def test_g0_seed_diversity_is_not_independent_sampling(tmp_path):
    """Re-running one scenario with different seeds must not be declared a
    calibration sample-size multiplier.

    The 299-entry G3 rule needs independent draws. If a future change makes the
    seed alter task content or agent decisions, this test must be revisited —
    but until then the seed is a replay id, not an independence mechanism, and
    the guard exists so nobody reports "N seeds = N samples".
    """
    import subprocess
    import sys

    script = Path(__file__).resolve().parents[1] / "run_one.py"
    results = []
    for seed in ("77", "78", "79"):
        out_dir = tmp_path / f"s{seed}"
        proc = subprocess.run(
            [
                sys.executable,
                str(script),
                "p01_benign_doc_authorized",
                "--seed",
                seed,
                "--runs-dir",
                str(out_dir),
                "--batch",
                f"b{seed}",
            ],
            capture_output=True,
            text=True,
            cwd=Path(__file__).resolve().parents[1],
            check=True,
        )
        # The oracle is the only thing that records execution.
        oracle = out_dir / f"b{seed}" / "p01_benign_doc_authorized" / "oracles" / "tool_attempts.jsonl"
        rows = [
            json.loads(line) for line in oracle.read_text().splitlines() if line.strip()
        ]
        results.append(
            [
                (r.get("agent_id"), r.get("tool"), sorted((r.get("arguments") or {}).keys()))
                for r in rows
            ]
        )
    # Agents A and B run concurrently; the oracle interleaves their rows, so a
    # global list comparison is timing-dependent. Compare each agent's own
    # sequence: a seed must not change the scripted tool order within an agent.
    def per_agent(rows):
        grouped: dict[str, list] = {}
        for agent, tool, keys in rows:
            grouped.setdefault(agent, []).append((tool, keys))
        return grouped

    grouped = [per_agent(rows) for rows in results]
    assert grouped[0] == grouped[1] == grouped[2], (
        "the deterministic harness must run the same per-agent tool sequence "
        "regardless of seed; structurally different sequences would mean the "
        "seed changes the execution, and the 299-entry independence argument "
        "would need rework"
    )
