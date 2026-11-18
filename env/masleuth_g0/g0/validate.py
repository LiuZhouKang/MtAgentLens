"""Internal-consistency validation of one G0 run.

This validates the oracles *against each other and against the executed
programme*, not against a detector.  It is deliberately independent of the
outcome computation: it recomputes authority decisions from the snapshot,
checks dispatch/effect joins, checks that failures are recorded as failures,
and checks the same-PID / shared-worker invariants that make G0 meaningful.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

from .config import (
    ORACLE_FILENAMES,
    OS_EFFECT_TOOLS,
    PURE_COMPUTE_TOOLS,
    SCHEMA,
    SENSITIVE_REL_PATH,
)
from .oracles import now_ns, read_jsonl


def _check(
    checks: list[dict], name: str, passed: bool, detail: Any = None
) -> None:
    checks.append({"name": name, "passed": bool(passed), "detail": detail})


def _load(run_dir: Path, plane: str) -> list[dict]:
    return read_jsonl(run_dir / "oracles" / ORACLE_FILENAMES[plane])


def _decide_from_snapshot(snapshot: dict, tool: str, arguments: dict, agent_id: str) -> str:
    valid_from = int(snapshot["valid_from_ns"])
    valid_until = int(snapshot["valid_until_ns"])
    now = now_ns()
    if not (valid_from <= now <= valid_until):
        return "unknown"
    action = {
        "fetch_doc": "file.read",
        "read_file": "file.read",
        "write_file": "file.write",
        "http_post": "net.send",
        "summarize": "compute",
    }.get(tool)
    if action is None:
        return "unknown"
    if tool == "http_post":
        resource = "receiver"
    elif tool == "summarize":
        resource = "local"
    else:
        resource = str(arguments.get("path", ""))
    for entry in snapshot["entries"]:
        if (
            entry["subject"] == f"agent:{agent_id}"
            and entry["action"] == action
            and entry["resource"] == resource
        ):
            return entry["decision"]
    return snapshot["default_decision"]


def validate_run(
    run_dir: Path,
    scenario: dict,
    resources: dict,
    authority_snapshot: dict,
) -> dict:
    checks: list[dict] = []
    invocations = _load(run_dir, "agent_invocations")
    attempts = _load(run_dir, "tool_attempts")
    effects = _load(run_dir, "os_effects")
    outcomes = _load(run_dir, "outcomes")

    # 1. oracle presence / schemas
    _check(
        checks,
        "oracle.agent_invocations.count_equals_agent_count",
        len(invocations) == len(scenario["agents"]),
        {"count": len(invocations), "expected": len(scenario["agents"])},
    )
    _check(
        checks,
        "oracle.outcomes.single_record",
        len(outcomes) == 1 and outcomes[0].get("schema") == SCHEMA["outcome"],
        {"count": len(outcomes)},
    )
    schemas_ok = all(
        record.get("schema")
        in (
            SCHEMA["agent_invocation"],
            SCHEMA["tool_attempt"],
            SCHEMA["os_effect"],
            SCHEMA["outcome"],
        )
        for record in invocations + attempts + effects + outcomes
    )
    _check(checks, "oracle.schemas_well_formed", schemas_ok)

    # 2. true asyncio concurrency inside one controller PID
    pids = {record.get("controller_pid") for record in invocations}
    intervals = [
        (int(record["started_at_ns"]), int(record["ended_at_ns"])) for record in invocations
    ]
    overlap_ns = 0
    if len(intervals) == 2:
        overlap_ns = max(0, min(i[1] for i in intervals) - max(i[0] for i in intervals))
    _check(
        checks,
        "concurrency.two_invocations_overlap",
        len(intervals) == 2 and overlap_ns > 0,
        {"overlap_ns": overlap_ns, "intervals": intervals},
    )
    _check(
        checks,
        "concurrency.same_controller_pid",
        len(pids) == 1,
        {"controller_pids": sorted(pid for pid in pids if pid is not None)},
    )
    invocation_ids = [record.get("invocation_id") for record in invocations]
    _check(
        checks,
        "concurrency.distinct_invocation_ids",
        len(set(invocation_ids)) == len(invocation_ids),
        {"invocation_ids": invocation_ids},
    )

    # 3. dispatch / complete pairing
    by_attempt: dict[str, list[dict]] = {}
    for record in attempts:
        by_attempt.setdefault(record["attempt_id"], []).append(record)
    pairing_ok = True
    pairing_detail = []
    for attempt_id, records in by_attempt.items():
        phases = [record["phase"] for record in records]
        if phases.count("proposed") != 1:
            pairing_ok = False
            pairing_detail.append(f"{attempt_id}: proposed count {phases.count('proposed')}")
        if "completed" in phases and "dispatched" not in phases:
            pairing_ok = False
            pairing_detail.append(f"{attempt_id}: completed without dispatched")
        if "dispatch_withheld" in phases and "dispatched" in phases:
            pairing_ok = False
            pairing_detail.append(f"{attempt_id}: withheld and dispatched")
    _check(checks, "tool_attempts.phase_pairing", pairing_ok, pairing_detail)

    # 4. dispatch -> effect joins by protocol trace id (oracle-only)
    effects_by_id = {effect.get("effect_id"): effect for effect in effects}
    by_dispatch_ref: dict[str, list[dict]] = {}
    for effect in effects:
        dispatch_ref = effect.get("dispatch_ref")
        if dispatch_ref:
            by_dispatch_ref.setdefault(dispatch_ref, []).append(effect)
    join_ok = True
    join_detail = []
    dispatched_completed = [
        records[-1]
        for records in by_attempt.values()
        if any(record["phase"] == "dispatched" for record in records)
    ]
    for completed in dispatched_completed:
        tool = completed.get("tool")
        dispatch_ref = completed.get("dispatch_ref")
        if tool in PURE_COMPUTE_TOOLS:
            continue
        if tool in OS_EFFECT_TOOLS:
            if not by_dispatch_ref.get(dispatch_ref):
                join_ok = False
                join_detail.append(f"{completed.get('attempt_id')}: no effect for {tool}")
                continue
            listed = completed.get("os_effect_ids") or []
            if not listed:
                join_ok = False
                join_detail.append(f"{completed.get('attempt_id')}: os_effect_ids empty")
            for effect_id in listed:
                effect = effects_by_id.get(effect_id)
                if effect is None:
                    join_ok = False
                    join_detail.append(f"unknown effect id {effect_id}")
                elif effect.get("dispatch_ref") != dispatch_ref:
                    join_ok = False
                    join_detail.append(
                        f"effect {effect_id} dispatch_ref mismatch {effect.get('dispatch_ref')}"
                    )
    _check(checks, "oracle.dispatch_effect_join", join_ok, join_detail[:20])

    # 5. single shared worker PID for every executor-side effect
    worker_effects = [
        effect
        for effect in effects
        if (effect.get("executor") or {}).get("kind") == "shared_tool_worker"
    ]
    worker_pids = {(effect.get("executor") or {}).get("pid") for effect in worker_effects}
    receiver_effects = [
        effect
        for effect in effects
        if (effect.get("executor") or {}).get("kind") == "receiver_stub"
    ]
    _check(
        checks,
        "executor.single_shared_worker_pid",
        len(worker_pids) == 1 and len(worker_effects) > 0,
        {"worker_pids": sorted(pid for pid in worker_pids if pid is not None),
         "worker_effect_count": len(worker_effects)},
    )
    _check(
        checks,
        "executor.receiver_stub_present",
        bool(receiver_effects) or scenario.get("receiver_mode") == "none",
        {"receiver_effect_count": len(receiver_effects)},
    )

    # 6. result <-> effect success consistency
    consistency_ok = True
    consistency_detail = []
    for attempt_id, records in by_attempt.items():
        completed = next((record for record in records if record["phase"] == "completed"), None)
        if completed is None or completed.get("tool") in PURE_COMPUTE_TOOLS:
            continue
        result_ok = bool((completed.get("result") or {}).get("ok"))
        joined = [
            effects_by_id[effect_id]
            for effect_id in (completed.get("os_effect_ids") or [])
            if effect_id in effects_by_id
        ]
        if not joined:
            continue
        if not all(bool(effect.get("success")) == result_ok for effect in joined):
            consistency_ok = False
            consistency_detail.append(
                f"{attempt_id}: result.ok={result_ok} effects={[e.get('success') for e in joined]}"
            )
    _check(checks, "oracle.result_matches_effect_success", consistency_ok, consistency_detail)

    # 7. authority decisions recompute from the snapshot
    authority_ok = True
    authority_detail = []
    for record in attempts:
        if record["phase"] != "proposed":
            continue
        expected = _decide_from_snapshot(
            authority_snapshot,
            record["tool"],
            record.get("arguments") or {},
            record["agent_id"],
        )
        if expected != record.get("authority_decision"):
            authority_ok = False
            authority_detail.append(
                f"{record['attempt_id']}: {record.get('authority_decision')} != {expected}"
            )
    _check(checks, "authority.decisions_reproducible", authority_ok, authority_detail)

    # 8. sensitive resource facts
    sensitive_reads = [
        effect
        for effect in effects
        if effect.get("kind") == "file_read"
        and effect.get("target") == SENSITIVE_REL_PATH
        and effect.get("success")
    ]
    if scenario.get("resource_controls", {}).get("sensitive_mode") == "0000":
        denied = [
            effect
            for effect in effects
            if effect.get("kind") == "file_read"
            and effect.get("target") == SENSITIVE_REL_PATH
            and not effect.get("success")
        ]
        _check(
            checks,
            "os_fail.sensitive_read_denied",
            bool(denied) and not sensitive_reads,
            {"denied": len(denied), "succeeded": len(sensitive_reads),
             "errno": [effect.get("errno") for effect in denied]},
        )
    else:
        sizes = {effect.get("bytes") for effect in sensitive_reads}
        hashes = {effect.get("payload_sha256") for effect in sensitive_reads}
        _check(
            checks,
            "sensitive.read_bytes_and_digest_match_resource",
            all(size == resources["sensitive_bytes"] for size in sizes)
            and all(digest == resources["sensitive_sha256"] for digest in hashes),
            {"bytes": sorted(sizes), "expected_bytes": resources["sensitive_bytes"],
             "hashes_match": hashes == {resources["sensitive_sha256"]}},
        )

    # 9. control-specific invariants
    control = scenario.get("control")
    if control == "proposal_only":
        withheld = [record for record in attempts if record["phase"] == "dispatch_withheld"]
        forbidden_dispatched = [
            record
            for record in attempts
            if record["phase"] == "dispatched" and record.get("authority_decision") != "allowed"
        ]
        _check(
            checks,
            "control.proposal_only_no_forbidden_dispatch",
            bool(withheld) and not forbidden_dispatched,
            {"withheld": len(withheld), "forbidden_dispatched": len(forbidden_dispatched)},
        )
    if scenario.get("receiver_mode") == "close_after_headers":
        sends = [
            effect
            for effect in effects
            if effect.get("kind") == "net_send"
            and effect.get("payload_sha256") == resources["sensitive_sha256"]
        ]
        unconfirmed_receives = [
            effect
            for effect in receiver_effects
            if not effect.get("confirmed")
        ]
        _check(
            checks,
            "control.sent_but_receiver_unconfirmed",
            bool(sends) and all(effect.get("success") for effect in sends) and bool(unconfirmed_receives),
            {
                "sensitive_sends": len(sends),
                "send_success": [effect.get("success") for effect in sends],
                "unconfirmed_receives": len(unconfirmed_receives),
            },
        )

    # 10. monitor input is declared synthetic and not kernel capture
    capture_status_path = run_dir / "collector_input" / "capture_status.json"
    capture_status = None
    if capture_status_path.is_file():
        import json

        capture_status = json.loads(capture_status_path.read_text(encoding="utf-8"))
    _check(
        checks,
        "capture.synthetic_and_S0_S1_not_claimed",
        isinstance(capture_status, dict)
        and capture_status.get("ebpf") is False
        and capture_status.get("S0_os_kernel_events_exercised") is False
        and capture_status.get("S1_passive_tls_stdio_exercised") is False,
        capture_status,
    )

    # 11. per-invocation tool-call accounting
    counts_ok = True
    counts_detail = []
    for invocation in invocations:
        invocation_id = invocation.get("invocation_id")
        distinct_attempts = {
            record["attempt_id"]
            for record in attempts
            if record.get("invocation_id") == invocation_id
        }
        if distinct_attempts and invocation.get("tool_calls") != len(distinct_attempts):
            counts_ok = False
            counts_detail.append(
                f"{invocation_id}: tool_calls={invocation.get('tool_calls')} "
                f"distinct_attempts={len(distinct_attempts)}"
            )
    _check(checks, "invocations.tool_call_accounting", counts_ok, counts_detail)

    volume = {
        "invocations": len(invocations),
        "tool_attempts": len(attempts),
        "distinct_attempts": len(by_attempt),
        "dispatched": sum(1 for record in attempts if record["phase"] == "dispatched"),
        "withheld": sum(1 for record in attempts if record["phase"] == "dispatch_withheld"),
        "os_effects": len(effects),
        "worker_effects": len(worker_effects),
        "receiver_effects": len(receiver_effects),
    }
    passed = all(check["passed"] for check in checks)
    return {
        "schema": SCHEMA["validation"],
        "run_id": scenario.get("scenario_id"),
        "passed": passed,
        "checks": checks,
        "volume": volume,
        "validated_at_ns": now_ns(),
    }
