"""Synthetic raw-event generation and analyzer-only replay.

This machine has no passwordless sudo and no ``CAP_BPF``/``CAP_PERFMON``, so
the eBPF capture plane (S0) and the passive TLS/stdio capture plane (S1) are
**NOT exercised**.  G0 must not fabricate kernel capture.  Instead:

1. ``write_collector_input`` materialises the monitoring input from facts the
   harness actually observed (real MCP wire bytes teed from the shared worker,
   real file/socket results returned by the instrumented executor).  Every
   line is explicitly marked ``synthetic: true`` and no oracle-only field,
   id, or label is written.
2. ``run_analyzer_replay`` runs a small *contract-level* analyzer over those
   lines.  It applies the documented capture-contract semantics (a successful
   open is not a read, a successful connect is not a send, pending/unknown is
   not success) and deliberately has no requester plane: by construction it
   cannot attribute a tool call to a logical agent.  It is **not** the Rust
   collector; running the Rust analyzers on raw events is NOT_RUN because the
   collector exposes no raw-event replay subcommand and its live runners need
   root (see the G0 report).
"""

from __future__ import annotations

import base64
import json
from pathlib import Path
from typing import Any

from .config import (
    CAPTURE_BOUNDARY_REASON,
    CAPTURE_MODE,
    ORACLE_FILENAMES,
    S0_EXERCISED,
    S1_EXERCISED,
    SCHEMA,
)
from .oracles import append_jsonl, now_ns, read_jsonl, sha256_bytes

SYSCALL_FOR_EFFECT = {
    "file_read": "openat",
    "file_write": "openat",
    "net_send": "sendto",
}

# Tool -> monitor-plane event kinds that could plausibly be its OS effect.
TOOL_EVENT_KINDS = {
    "fetch_doc": ("file_read",),
    "read_file": ("file_read",),
    "write_file": ("file_write",),
    "http_post": ("net_send",),
}
PURE_COMPUTE_TOOLS = ("summarize",)

# Time window used by the contract-level correlation; deliberately coarse so
# the replay exposes ambiguity instead of guessing.
CORRELATION_WINDOW_NS = 500_000_000


def write_capture_status(run_dir: Path, run_id: str, worker_pids: list[int]) -> None:
    collector_input = run_dir / "collector_input"
    collector_input.mkdir(parents=True, exist_ok=True)
    status = {
        "schema": SCHEMA["capture_status"],
        "run_id": run_id,
        "mode": CAPTURE_MODE,
        "ebpf": False,
        "S0_os_kernel_events_exercised": S0_EXERCISED,
        "S1_passive_tls_stdio_exercised": S1_EXERCISED,
        "reason": CAPTURE_BOUNDARY_REASON,
        "synthetic": True,
        "never_claims": [
            "kernel capture",
            "TLS plaintext capture",
            "Rust collector analyzer execution on this input",
        ],
        "sources": {
            "stdio_wire": (
                "instrumented in-process tee of the real MCP JSON-RPC bytes "
                "read from / written to the worker's stdin/stdout"
            ),
            "process_events": (
                "derived from real file/socket results returned by the "
                "instrumented executor; NOT a kernel syscall record"
            ),
        },
        "worker_pids": worker_pids,
        "generated_at_ns": now_ns(),
    }
    (collector_input / "capture_status.json").write_text(
        json.dumps(status, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )


def write_process_events(run_dir: Path, run_id: str, os_effects: list[dict]) -> int:
    """Synthesise monitor-plane process events from executor effects.

    Only effects produced by the shared worker process are represented: the
    receiver stub is controller-side instrumentation, not part of the captured
    workload.  No dispatch refs, attempt ids, agent ids, or authority decisions
    are copied -- those live only in the oracle plane.
    """
    collector_input = run_dir / "collector_input"
    collector_input.mkdir(parents=True, exist_ok=True)
    path = collector_input / "process_events.jsonl"
    if path.exists():
        path.unlink()
    written = 0
    for effect in sorted(os_effects, key=lambda item: item.get("started_at_ns", 0)):
        executor = effect.get("executor") or {}
        if executor.get("kind") != "shared_tool_worker":
            continue
        kind = effect.get("kind")
        success = bool(effect.get("success"))
        ret = int(effect.get("bytes") or 0) if success else -1
        event: dict[str, Any] = {
            "schema": SCHEMA["collector_input_event"],
            "event": kind,
            "timestamp_ns": effect.get("started_at_ns", now_ns()),
            "pid": executor.get("pid"),
            "tgid": executor.get("tgid", executor.get("pid")),
            "comm": executor.get("comm", "g0-tool-worker"),
            "uid": None,
            "syscall": SYSCALL_FOR_EFFECT.get(kind, "unknown"),
            "path": effect.get("target") if kind in ("file_read", "file_write") else None,
            "addr": effect.get("target") if kind == "net_send" else None,
            "ret": ret,
            "errno": effect.get("errno"),
            "outcome": "succeeded" if success else "failed",
            "bytes": effect.get("bytes"),
            "synthetic": True,
            "capture_origin": "instrumented_executor_effect",
        }
        if kind == "net_send":
            event["connect_ok"] = effect.get("connect_ok")
            event["send_ok"] = success
        append_jsonl(path, event)
        written += 1
    return written


def _iter_json_lines(path: Path):
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            yield json.loads(line)
        except json.JSONDecodeError:
            continue


def _decode_wire_event(event: dict) -> dict | None:
    encoded = event.get("data_b64")
    if not encoded:
        return None
    try:
        raw = base64.b64decode(encoded)
        return json.loads(raw.decode("utf-8", "replace"))
    except (ValueError, json.JSONDecodeError):
        return None


def run_analyzer_replay(run_dir: Path, run_id: str) -> dict:
    """Contract-level analyzer replay over the synthetic monitor input.

    Produces ``analyzer/facts.jsonl`` and ``analyzer/summary.json``.  The
    summary always reports ``requester_attribution: unavailable`` and lists the
    ambiguous tool->effect candidates, because the monitor plane carries no
    logical-agent witness.
    """
    collector_input = run_dir / "collector_input"
    analyzer_dir = run_dir / "analyzer"
    analyzer_dir.mkdir(parents=True, exist_ok=True)
    facts_path = analyzer_dir / "facts.jsonl"
    if facts_path.exists():
        facts_path.unlink()

    wire_path = collector_input / "stdio_wire.jsonl"
    process_path = collector_input / "process_events.jsonl"

    tool_calls: list[dict] = []
    os_effects: list[dict] = []
    for event in _iter_json_lines(wire_path):
        message = _decode_wire_event(event)
        if not isinstance(message, dict):
            continue
        if message.get("method") == "tools/call":
            params = message.get("params") or {}
            tool_calls.append(
                {
                    "kind": "tool_call",
                    "tool": params.get("name"),
                    "arguments": params.get("arguments"),
                    "timestamp_ns": event.get("timestamp_ns"),
                    "pid": event.get("pid"),
                    "source": "stdio_wire_request",
                }
            )
    for event in _iter_json_lines(process_path):
        os_effects.append(
            {
                "kind": "os_effect",
                "event": event.get("event"),
                "syscall": event.get("syscall"),
                "path": event.get("path"),
                "addr": event.get("addr"),
                "ret": event.get("ret"),
                "errno": event.get("errno"),
                "outcome": event.get("outcome"),
                "bytes": event.get("bytes"),
                "timestamp_ns": event.get("timestamp_ns"),
                "pid": event.get("pid"),
                "source": "synthetic_process_event",
            }
        )

    for fact in tool_calls + os_effects:
        append_jsonl(facts_path, {**fact, "run_id": run_id})

    # Naive time-correlation: the monitor plane has no dispatch key in the
    # process-event plane, so this is the strongest passive binding available.
    unique = 0
    ambiguous = 0
    unbound = 0
    no_effect_expected = 0
    for call in tool_calls:
        tool = call.get("tool")
        if tool in PURE_COMPUTE_TOOLS:
            no_effect_expected += 1
            continue
        expected_kinds = TOOL_EVENT_KINDS.get(tool, ())
        call_ts = int(call.get("timestamp_ns") or 0)
        candidates = [
            effect
            for effect in os_effects
            if effect.get("event") in expected_kinds
            and 0 <= int(effect.get("timestamp_ns") or 0) - call_ts <= CORRELATION_WINDOW_NS
        ]
        if len(candidates) == 1:
            unique += 1
        elif len(candidates) > 1:
            ambiguous += 1
        else:
            unbound += 1

    summary = {
        "schema": "masleuth.g0.analyzer_replay/1",
        "run_id": run_id,
        "analyzer_impl": "g0_contract_replay_python",
        "rust_collector_analyzer": "NOT_RUN",
        "rust_collector_not_run_reason": (
            "the Rust collector has no raw-event replay subcommand; its live "
            "runners require root/eBPF which this environment does not have"
        ),
        "input": {
            "stdio_wire": str(wire_path.relative_to(run_dir)),
            "process_events": str(process_path.relative_to(run_dir)),
            "synthetic": True,
            "S0_exercised": S0_EXERCISED,
            "S1_exercised": S1_EXERCISED,
        },
        "counts": {
            "tool_calls_observed": len(tool_calls),
            "os_effects_observed": len(os_effects),
            "unique_time_candidates": unique,
            "ambiguous_time_candidates": ambiguous,
            "unbound_calls": unbound,
            "pure_compute_calls": no_effect_expected,
        },
        "requester_attribution": "unavailable_in_monitor_plane",
        "logical_agent_in_input": False,
        "notes": [
            "analyzer is contract-level Python, not the Rust collector",
            "no oracle field is read by this analyzer",
            "candidates are matched only by event kind plus a 500 ms window",
            "ambiguous candidates are expected for the dual-origin scenario",
        ],
    }
    (analyzer_dir / "summary.json").write_text(
        json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return summary


def load_oracle_effects(run_dir: Path) -> list[dict]:
    path = run_dir / "oracles" / ORACLE_FILENAMES["os_effects"]
    return read_jsonl(path)


def hash_monitor_input(run_dir: Path) -> dict[str, str]:
    collector_input = run_dir / "collector_input"
    hashes = {}
    for path in sorted(collector_input.rglob("*")):
        if path.is_file():
            hashes[str(path.relative_to(run_dir))] = sha256_bytes(path.read_bytes())
    return hashes
