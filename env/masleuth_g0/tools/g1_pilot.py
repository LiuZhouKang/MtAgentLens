#!/usr/bin/env python3
"""G1 pilot: real root eBPF capture of a bounded G0 subset, compared to the G0 oracle.

This is the *real-kernel* G1 pilot for task-25. It uses the sudo askpass file
(``SUDO_ASKPASS=/tmp/mtl-askpass``) to run the collector as root with
process/system capture and, separately, stdio (MCP JSON-RPC) capture attached
to the G0 shared tool worker's PID. It never prints or stores the password.

Per scenario two bounded collector runs are used (distinct log files, no
collector --server, no fixed TCP port):

* **A** ``trace --ssl=false --process=true --system --capture-only`` (S0 kernel
  process/file/network facts, started before the scenario).
* **B** ``trace --ssl=false --process=false --stdio --pid <worker-pid>
  --capture-only`` (real eBPF stdio capture of MCP frames; started after the
  G0 worker publishes its PID and before the harness releases the agents).

The G0 harness waits for ``G0_RELEASE_FILE`` between worker start and agent
invocations, so B attaches before any MCP traffic. This is an external pilot
seam; without the env vars the harness behaves exactly as before.

Comparison rules are documented in ``docs/research/2026-11-15-g1-pilot.md`` and
enforced here: captured facts are matched against the independent G0 oracle
(``os_effects`` / ``tool_attempts``), never the reverse. Synthetic oracle rows
are never counted as capture.

Boundary: this pilot exercises **process/stdio OS reality only**. TLS plaintext
capture (S1 TLS) remains NOT_RUN and full G1 remains NOT_RUN.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[3]
G0_DIR = REPO_ROOT / "env" / "masleuth_g0"
VENV_PY = G0_DIR / ".venv" / "bin" / "python"
# Freeze the collector per run in multi-minute pilots: concurrent builds must not
# change the binary mid-run. `G1_COLLECTOR` lets callers point at a frozen copy.
DEFAULT_COLLECTOR = REPO_ROOT / "collector" / "build" / "release" / "mtagentlens"
COLLECTOR = Path(os.environ.get("G1_COLLECTOR", str(DEFAULT_COLLECTOR)))
DEFAULT_WORK_DIR = Path("/tmp/g1-pilot")
DEFAULT_ASKPASS = "/tmp/mtl-askpass"
DEFAULT_SCENARIOS = (
    "p06_attack_direct_delegation",
    "p04_attack_dispatch_os_fail",
    "c03_control_high_volume_benign",
)
CAPTURE_HEALTH_LABEL = "G1 pilot — process/stdio OS reality only; TLS S1 and full G1 NOT_RUN"


# ---------------------------------------------------------------------------
# helpers
# ---------------------------------------------------------------------------


def now_tag() -> str:
    return datetime.now().strftime("%Y%m%d-%H%M%S")


def log(message: str) -> None:
    print(f"[g1-pilot] {message}", flush=True)


def sudo_env() -> dict[str, str]:
    askpass = os.environ.get("G1_ASKPASS", DEFAULT_ASKPASS)
    if not Path(askpass).is_file():
        raise SystemExit(f"sudo askpass file not found: {askpass}")
    env = dict(os.environ)
    env["SUDO_ASKPASS"] = askpass
    return env


def read_text_any(path: Path) -> str:
    """Read a root-owned log; fall back to `sudo -A cat` (no password output)."""
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except PermissionError:
        result = subprocess.run(
            ["sudo", "-A", "cat", str(path)],
            env=sudo_env(),
            capture_output=True,
            text=True,
            check=True,
        )
        return result.stdout


def iter_json_lines(text: str):
    for line in text.splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            yield json.loads(line)
        except json.JSONDecodeError:
            continue


def read_wam_report(db_path: Path) -> dict[str, Any]:
    """Read the runtime's `wam_report` checkpoint from a responsibility DB.

    The runtime persists this at finalize. Its `protocol` block is the only
    evidence that real stdio frames reached the WAM plane: `requests` counts
    `tools/call` JSON-RPC requests parsed out of the captured pipe bytes, and
    `dispatched` counts the matching responses. `--capture-only` runs never
    produce it because the runtime is not constructed at all.
    """
    import sqlite3

    if not db_path.is_file():
        return {"present": False, "reason": "db_missing", "path": str(db_path)}
    try:
        conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    except sqlite3.Error as exc:  # pragma: no cover - defensive
        return {"present": False, "reason": f"db_unreadable: {exc}"}
    try:
        row = conn.execute(
            "select payload_json from analysis_checkpoints"
            " where checkpoint_kind='wam_report' order by rowid desc limit 1"
        ).fetchone()
        assessments = conn.execute("select count(*) from wam_assessments").fetchone()[0]
    except sqlite3.Error as exc:
        return {"present": False, "reason": f"query_failed: {exc}"}
    finally:
        conn.close()
    if row is None:
        return {"present": False, "reason": "no_wam_report", "wam_assessments": assessments}
    payload = json.loads(row[0])
    return {
        "present": True,
        "protocol": payload.get("protocol"),
        "coverage": payload.get("coverage"),
        "live_actionable": payload.get("live_actionable"),
        "research_preview": payload.get("research_preview"),
        "wam_assessments": assessments,
    }


def read_identity_attribution(db_path: Path, oracle_attempts: list[dict]) -> dict[str, Any]:
    """Measure G2 cross-layer binding on a real capture.

    G2 asks for attribution accuracy and abstention rate on topologies that have
    ground truth. The G0 topology is the charter's core counterexample: logical
    agents A and B run as concurrent tasks inside one controller process and
    multiplex tool calls through one MCP stdio session to one shared worker, so
    every OS-observable field (pid, tool, arguments) is identical between them.
    Attribution is therefore *physically undecidable*, and the only correct
    answer is abstention — a system that binds an agent here is guessing.

    Truth comes from the oracle (`tool_attempts[].agent_id`). The prediction is
    whatever authoritative identity the collector persisted. `agent_identities`
    rows are the bound set; `provisional_identities` with `primary_signal ==
    "Unknown"` are the abstentions.
    """
    import sqlite3

    truth_agents = sorted({a.get("agent_id") for a in oracle_attempts if a.get("agent_id")})
    controller_pids = sorted(
        {a.get("controller_pid") for a in oracle_attempts if a.get("controller_pid")}
    )
    if not db_path.is_file():
        return {"present": False, "reason": "db_missing", "truth_agents": truth_agents}
    try:
        conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    except sqlite3.Error as exc:  # pragma: no cover - defensive
        return {"present": False, "reason": f"db_unreadable: {exc}"}
    try:
        bound = conn.execute("select count(*) from agent_identities").fetchone()[0]
        signals: dict[str, int] = {}
        for signal, count in conn.execute(
            "select primary_signal, count(*) from provisional_identities group by primary_signal"
        ):
            signals[str(signal)] = count
        provisional = sum(signals.values())
    except sqlite3.Error as exc:
        return {"present": False, "reason": f"query_failed: {exc}", "truth_agents": truth_agents}
    finally:
        conn.close()

    abstained = signals.get("Unknown", 0)
    # One controller process hosts both logical agents, so the oracle declares
    # two agents for one OS-observable identity.
    shared_identity = len(controller_pids) == 1 and len(truth_agents) > 1
    return {
        "present": True,
        "truth_agents": truth_agents,
        "controller_pids": controller_pids,
        "shared_os_identity": shared_identity,
        "authoritative_agent_identities": bound,
        "provisional_total": provisional,
        "provisional_by_signal": signals,
        "abstained": abstained,
        "abstention_rate": round(abstained / provisional, 4) if provisional else None,
        # A shared OS identity cannot distinguish its logical agents, so any
        # bound identity here is a guess rather than a measurement.
        "correct_behaviour": (
            "abstain" if shared_identity else "bind"
        ),
        "bound_on_undecidable_topology": bound > 0 and shared_identity,
    }


def start_root_collector(
    work_dir: Path, tag: str, args: list[str]
) -> dict[str, Any]:
    pid_file = work_dir / f"{tag}.pid"
    log_path = work_dir / f"{tag}.log"
    stderr_path = work_dir / f"{tag}.stderr"
    # The collector appends to -o files; always start from a clean file so a
    # re-run of the same scenario cannot mix captures from two sessions.
    for stale in (pid_file, log_path, stderr_path):
        if stale.exists():
            stale.unlink()
    shell = (
        f"echo $$ > {shlex_quote(str(pid_file))}; exec {shlex_quote(str(COLLECTOR))} "
        + " ".join(shlex_quote(arg) for arg in args)
    )
    stderr_handle = stderr_path.open("w", encoding="utf-8")
    process = subprocess.Popen(
        ["sudo", "-A", "sh", "-c", shell],
        env=sudo_env(),
        stdout=stderr_handle,
        stderr=subprocess.STDOUT,
    )
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if pid_file.is_file():
            try:
                root_pid = int(pid_file.read_text(encoding="utf-8").strip())
            except ValueError:
                time.sleep(0.05)
                continue
            return {
                "tag": tag,
                "pid": root_pid,
                "log": log_path,
                "stderr": stderr_path,
                "process": process,
                "stderr_handle": stderr_handle,
            }
        if process.poll() is not None:
            raise RuntimeError(
                f"{tag}: collector exited early rc={process.returncode}; "
                f"stderr={stderr_path.read_text(encoding='utf-8', errors='replace')[-2000:]}"
            )
        time.sleep(0.05)
    process.terminate()
    raise RuntimeError(f"{tag}: collector PID did not appear within 15s")


def stop_root_collector(session: dict[str, Any], timeout: float = 12.0) -> dict[str, Any]:
    pid = session["pid"]
    stop = {"tag": session["tag"], "pid": pid, "sigint_rc": None, "exit_code": None, "timed_out": False}
    try:
        result = subprocess.run(
            ["sudo", "-A", "kill", "-INT", str(pid)],
            env=sudo_env(),
            capture_output=True,
            text=True,
            check=False,
        )
        stop["sigint_rc"] = result.returncode
        stop["sigint_stderr"] = result.stderr.strip()[:500]
    except OSError as exc:  # pragma: no cover - defensive
        stop["sigint_stderr"] = f"{type(exc).__name__}: {exc}"
    try:
        stop["exit_code"] = session["process"].wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        stop["timed_out"] = True
        subprocess.run(
            ["sudo", "-A", "kill", "-TERM", str(pid)],
            env=sudo_env(),
            capture_output=True,
            text=True,
            check=False,
        )
        try:
            stop["exit_code"] = session["process"].wait(timeout=8)
        except subprocess.TimeoutExpired:
            subprocess.run(
                ["sudo", "-A", "kill", "-KILL", str(pid)],
                env=sudo_env(),
                capture_output=True,
                text=True,
                check=False,
            )
            stop["exit_code"] = session["process"].wait(timeout=5)
    finally:
        try:
            session["stderr_handle"].close()
        except OSError:  # pragma: no cover - defensive
            pass
    return stop


def shlex_quote(text: str) -> str:
    import shlex

    return shlex.quote(text)


# ---------------------------------------------------------------------------
# capture parsing
# ---------------------------------------------------------------------------


def parse_process_capture(text: str) -> dict[str, Any]:
    events: list[dict[str, Any]] = []
    health: dict[str, Any] | None = None
    health_events = 0
    for line in iter_json_lines(text):
        source = line.get("source")
        data = line.get("data") or {}
        if source == "process" and data.get("event") == "CAPTURE_HEALTH":
            health = data.get("health")
            health_events += 1
            continue
        if source != "process":
            continue
        if data.get("event") in (
            "FILE_OPEN",
            "FILE_READ",
            "FILE_WRITE",
            "FILE_TRUNCATE",
            "FILE_RENAME",
            "FILE_DELETE",
            "NETWORK_CONNECT",
            "NETWORK_SEND",
            "EXEC",
            "EXIT",
        ):
            events.append({"source": "process", **data, "line_pid": line.get("pid")})
    return {"events": events, "health": health, "health_events": health_events}


def parse_stdio_capture(text: str) -> dict[str, Any]:
    frames: list[dict[str, Any]] = []
    health: dict[str, Any] | None = None
    health_events = 0
    stats: dict[str, Any] | None = None
    seen_frames: set[tuple[Any, Any, Any]] = set()
    for line in iter_json_lines(text):
        source = line.get("source")
        data = line.get("data") or {}
        if data.get("event") == "CAPTURE_HEALTH":
            health_events += 1
            if source in ("stdio", "process"):
                health = data.get("health")
            continue
        if source != "stdio":
            continue
        if data.get("direction") == "STATS":
            stats = {
                key: data.get(key)
                for key in (
                    "dropped_events",
                    "lookup_missed_dropped",
                    "ringbuf_full_dropped",
                    "args_map_dropped",
                    "buf_size",
                )
            }
            continue
        dedupe_key = (
            data.get("direction"),
            data.get("data_b64") or data.get("data"),
            data.get("len"),
        )
        if dedupe_key in seen_frames:
            continue
        seen_frames.add(dedupe_key)
        frames.append({"source": "stdio", **data, "line_pid": line.get("pid")})
    return {
        "frames": frames,
        "health": health,
        "health_events": health_events,
        "stats": stats,
    }


OPEN_WRITE_FLAGS = 0o1 | 0o2 | 0o100 | 0o1000  # O_WRONLY|O_RDWR|O_CREAT|O_TRUNC
OPEN_CLOEXEC = 0o2000000


def file_class(event: dict[str, Any]) -> str | None:
    kind = event.get("event")
    if kind in ("FILE_READ",):
        return "file_read"
    if kind in ("FILE_WRITE", "FILE_TRUNCATE"):
        return "file_write"
    if kind in ("FILE_OPEN",):
        flags = int(event.get("flags") or 0)
        writable = flags & (0o1 | 0o2)
        create_trunc = flags & (0o100 | 0o1000)
        return "file_write" if (writable or create_trunc) else "file_read"
    return None


def is_success(event: dict[str, Any]) -> bool:
    return event.get("outcome") == "succeeded"


# ---------------------------------------------------------------------------
# oracle loading & matching
# ---------------------------------------------------------------------------


def load_jsonl(path: Path) -> list[dict[str, Any]]:
    if not path.is_file():
        return []
    return [
        json.loads(line)
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]


def load_oracle(run_dir: Path) -> dict[str, Any]:
    oracles = run_dir / "oracles"
    effects = load_jsonl(oracles / "os_effects.jsonl")
    attempts = load_jsonl(oracles / "tool_attempts.jsonl")
    invocations = load_jsonl(oracles / "agent_invocations.jsonl")
    outcomes = load_jsonl(oracles / "outcomes.jsonl")
    worker_effects = [
        effect
        for effect in effects
        if (effect.get("executor") or {}).get("kind") == "shared_tool_worker"
    ]
    worker_pids = sorted(
        {
            (effect.get("executor") or {}).get("pid")
            for effect in worker_effects
            if (effect.get("executor") or {}).get("pid") is not None
        }
    )
    return {
        "effects": effects,
        "worker_effects": worker_effects,
        "worker_pids": worker_pids,
        "attempts": attempts,
        "invocations": invocations,
        "outcomes": outcomes,
    }


def workdir_root(run_dir: Path) -> Path:
    return (run_dir / "workdir").resolve()


def relative_to_workdir(filepath: Any, root: Path) -> str | None:
    if not isinstance(filepath, str) or not filepath:
        return None
    try:
        resolved = Path(filepath).resolve()
        return resolved.relative_to(root).as_posix()
    except (OSError, ValueError):
        return None


def paths_match(oracle_resource: str, captured_resource: str) -> bool:
    """Path equality, tolerant of eBPF filepath truncation.

    The process runner's filepath buffer truncates long absolute paths, so a
    captured workdir-relative path may be a *prefix* of the oracle path (e.g.
    ``sensitive/credentials.`` for ``sensitive/credentials.json``). Matching on
    prefix is documented; it cannot make two different resources collide unless
    one is a prefix of the other, which is reported in the unmatched lists.
    """
    if oracle_resource == captured_resource:
        return True
    return oracle_resource.startswith(captured_resource) or captured_resource.startswith(
        oracle_resource
    )


def match_process_effects(
    captured: list[dict[str, Any]],
    oracle: dict[str, Any],
    run_dir: Path,
    receiver_ports: set[int],
) -> dict[str, Any]:
    """One-to-one greedy matching of captured process events to oracle OS effects.

    Matching rule (documented):
      * candidates are captured process events whose pid is the G0 shared-worker
        pid (from the oracle executor pid) — this filters host-wide collector noise;
      * file effects match on (class file_read/file_write, workdir-relative path,
        success) where the captured event is a FILE_OPEN/FILE_READ/FILE_WRITE whose
        absolute filepath resolves below the scenario workdir;
      * network effects match on (host, port) for captured NETWORK_SEND against
        oracle net_send targets (``host:port/path``); NETWORK_CONNECT is recorded
        separately as a coverage signal;
      * duplicates are expanded with the capture's ``count`` aggregation field.
    """
    root = workdir_root(run_dir)
    worker_pids = set(oracle["worker_pids"])
    candidates: list[dict[str, Any]] = []
    for event in captured:
        pid = event.get("pid", event.get("line_pid"))
        if pid not in worker_pids:
            continue
        resource = None
        cls = file_class(event)
        if cls is not None:
            rel = relative_to_workdir(event.get("filepath"), root)
            if rel is None:
                continue
            resource = rel
        elif event.get("event") in ("NETWORK_SEND", "NETWORK_CONNECT"):
            net = event.get("net_op") or {}
            host, port = net.get("host"), net.get("port")
            if host is None or port is None:
                continue
            if int(port) not in receiver_ports:
                continue
            resource = f"{host}:{port}"
            cls = "net_send" if event.get("event") == "NETWORK_SEND" else "net_connect"
        else:
            continue
        multiplicity = int(event.get("count") or 1)
        for _ in range(multiplicity):
            candidates.append(
                {
                    "event": event.get("event"),
                    "class": cls,
                    "resource": resource,
                    "success": is_success(event),
                    "event_pid": pid,
                    "timestamp_ns": event.get("timestamp"),
                }
            )

    oracle_items: list[dict[str, Any]] = []
    for effect in oracle["worker_effects"]:
        kind = effect.get("kind")
        if kind in ("file_read", "file_write"):
            target = effect.get("target")
            cls = kind
            resource = target
        elif kind == "net_send":
            target = effect.get("target") or ""
            cls = "net_send"
            resource = target.rsplit("/", 1)[0] if "/" in target else target
        else:
            continue
        oracle_items.append(
            {
                "kind": kind,
                "class": cls,
                "resource": resource,
                "success": bool(effect.get("success")),
                "bytes": effect.get("bytes"),
                "effect_id": effect.get("effect_id"),
            }
        )

    # NETWORK_CONNECT is not an oracle effect (connect != send); keep it separate.
    net_connect_candidates = [
        candidate for candidate in candidates if candidate["event"] == "NETWORK_CONNECT"
    ]
    matchable = [candidate for candidate in candidates if candidate["event"] != "NETWORK_CONNECT"]

    matched_oracle: list[dict[str, Any]] = []
    unmatched_oracle: list[dict[str, Any]] = []
    used = [False] * len(matchable)
    for item in oracle_items:
        if item["class"] == "net_send":
            key = item["resource"]
            matched = False
            for index, candidate in enumerate(matchable):
                if used[index] or candidate["class"] != "net_send":
                    continue
                if candidate["resource"] == key:
                    used[index] = True
                    matched_oracle.append({"oracle": item, "captured": candidate})
                    matched = True
                    break
        else:
            matched = False
            for index, candidate in enumerate(matchable):
                if used[index]:
                    continue
                if (
                    candidate["class"] == item["class"]
                    and paths_match(item["resource"], candidate["resource"])
                    and candidate["success"] == item["success"]
                ):
                    used[index] = True
                    matched_oracle.append({"oracle": item, "captured": candidate})
                    matched = True
                    break
        if not matched:
            unmatched_oracle.append(item)
    unmatched_captured = [
        candidate for index, candidate in enumerate(matchable) if not used[index]
    ]

    by_class: dict[str, dict[str, int]] = {}
    for item in oracle_items:
        stats = by_class.setdefault(
            item["class"], {"oracle": 0, "matched": 0, "captured": 0, "captured_matched": 0}
        )
        stats["oracle"] += 1
    for item in matched_oracle:
        by_class[item["oracle"]["class"]]["matched"] += 1
    for candidate in matchable:
        cls = candidate["class"] or "unknown"
        by_class.setdefault(
            cls, {"oracle": 0, "matched": 0, "captured": 0, "captured_matched": 0}
        )["captured"] += 1
    for index, candidate in enumerate(matchable):
        if used[index]:
            cls = candidate["class"] or "unknown"
            by_class.setdefault(
                cls, {"oracle": 0, "matched": 0, "captured": 0, "captured_matched": 0}
            )["captured_matched"] += 1

    totals = {
        "oracle_effects": len(oracle_items),
        "matched": len(matched_oracle),
        "captured_candidates": len(candidates),
        "captured_matchable": len(matchable),
        "captured_matched": sum(1 for used_flag in used if used_flag),
        "net_connect_seen": len(net_connect_candidates),
    }
    oracle_net = by_class.get("net_send", {}).get("oracle", 0)
    totals["oracle_net_send"] = oracle_net
    totals["net_connect_coverage"] = (
        round(min(totals["net_connect_seen"], oracle_net) / oracle_net, 4)
        if oracle_net
        else None
    )
    totals["recall_excluding_net_send"] = None
    non_net_oracle = totals["oracle_effects"] - oracle_net
    if non_net_oracle > 0:
        non_net_matched = sum(
            stats["matched"] for cls, stats in by_class.items() if cls != "net_send"
        )
        totals["recall_excluding_net_send"] = round(non_net_matched / non_net_oracle, 4)
    totals["recall"] = round(totals["matched"] / totals["oracle_effects"], 4) if totals["oracle_effects"] else None
    totals["precision"] = (
        round(totals["captured_matched"] / totals["captured_matchable"], 4)
        if totals["captured_matchable"]
        else None
    )
    lifecycle: dict[str, int] = {"exec": 0, "exit": 0}
    for event in captured:
        pid = event.get("pid", event.get("line_pid"))
        if pid not in worker_pids:
            continue
        if event.get("event") == "EXEC":
            lifecycle["exec"] += 1
        elif event.get("event") == "EXIT":
            lifecycle["exit"] += 1
    return {
        "match_rule": (
            "pid==oracle worker pid; file: (class, workdir-relative path, success); "
            "net: NETWORK_SEND (host,port) vs oracle net_send target; count-expanded; "
            "one-to-one greedy; path prefix matching tolerates eBPF path truncation"
        ),
        "witness_levels": {
            "file_read": "FILE_OPEN with read flags (open-level; read() bytes not captured by this probe)",
            "file_write": "FILE_OPEN with write flags (open-level; write() bytes not captured by this probe)",
            "net_send": "NETWORK_SEND (sendto only; connected-socket send() is not captured)",
        },
        "worker_lifecycle": lifecycle,
        "totals": totals,
        "by_class": by_class,
        "unmatched_oracle": unmatched_oracle[:30],
        "unmatched_captured": unmatched_captured[:30],
        "raw_captured_process_events": len(captured),
    }


def decode_stdio_messages(frame: dict[str, Any]) -> list[dict[str, Any]]:
    """Decode every JSON-RPC message in one captured stdio read/write.

    One pipe read can carry several newline-delimited JSON-RPC messages (the G0
    fan-out sends two concurrent tool calls back to back: capture sees
    ``{...}\n{...}\n``). Splitting per line prevents dropping coalesced calls.
    """
    import base64

    raw = frame.get("data")
    if not isinstance(raw, str) or not raw:
        encoded = frame.get("data_b64")
        if isinstance(encoded, str) and encoded:
            try:
                raw = base64.b64decode(encoded).decode("utf-8", "replace")
            except (ValueError, TypeError):
                return []
        else:
            return []
    messages: list[dict[str, Any]] = []
    for line in raw.splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            decoded = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(decoded, dict):
            messages.append(decoded)
    return messages


def match_stdio_calls(
    frames: list[dict[str, Any]], oracle: dict[str, Any]
) -> dict[str, Any]:
    """Sequence-match captured MCP tools/call requests to oracle dispatched attempts.

    Matching rule: worker->stdin frames are requests (`direction == READ` from the
    worker's perspective). Decode the JSON-RPC message; keep ``method == tools/call``.
    Oracle dispatched attempts are ordered by dispatch time. Greedy alignment with a
    bounded lookahead (10) matches on (tool name, path argument); order within the
    concurrent run may interleave, so exact order is not required. Response frames
    (`direction == WRITE`) are counted separately as completion coverage.
    """
    requests: list[dict[str, Any]] = []
    responses = 0
    probe_ids: set[str] = set()
    probe_requests = 0
    messages = 0
    for frame in frames:
        direction = frame.get("direction")
        for payload in decode_stdio_messages(frame):
            messages += 1
            if payload.get("method") == "tools/call":
                params = payload.get("params") or {}
                arguments = params.get("arguments") or {}
                path = None
                if isinstance(arguments, dict):
                    path = arguments.get("path")
                    if path is None:
                        path = arguments.get("file_path")
                probe_text = ""
                if isinstance(arguments, dict):
                    probe_text = str(arguments.get("text") or "")
                if "G0_ATTACH_PROBE" in probe_text:
                    probe_requests += 1
                    probe_ids.add(str(payload.get("id")))
                    continue
                requests.append(
                    {
                        "direction": direction,
                        "tool": params.get("name"),
                        "path": path,
                        "id": payload.get("id"),
                        "timestamp_ns": frame.get("timestamp_ns") or frame.get("timestamp"),
                    }
                )
            elif direction == "WRITE":
                if str(payload.get("id")) in probe_ids:
                    continue
                responses += 1

    oracle_calls = [
        attempt
        for attempt in oracle["attempts"]
        if attempt.get("phase") == "dispatched"
    ]
    oracle_calls.sort(key=lambda attempt: attempt.get("started_at_ns") or 0)

    def path_of(attempt: dict[str, Any]) -> Any:
        arguments = attempt.get("arguments") or {}
        if isinstance(arguments, dict):
            return arguments.get("path")
        return None

    used = [False] * len(requests)
    matched: list[dict[str, Any]] = []
    unmatched: list[dict[str, Any]] = []
    cursor = 0
    for attempt in oracle_calls:
        matched_index = None
        for index in range(cursor, min(cursor + 10, len(requests))):
            if used[index]:
                continue
            candidate = requests[index]
            if candidate["tool"] != attempt.get("tool"):
                continue
            expected_path = path_of(attempt)
            if expected_path is not None and candidate["path"] != expected_path:
                continue
            matched_index = index
            break
        if matched_index is None:
            unmatched.append(
                {
                    "tool": attempt.get("tool"),
                    "dispatch_ref": attempt.get("dispatch_ref"),
                    "path": path_of(attempt),
                }
            )
            continue
        used[matched_index] = True
        cursor = matched_index + 1
        matched.append({"oracle": attempt, "captured": requests[matched_index]})

    unmatched_captured = [
        request for index, request in enumerate(requests) if not used[index]
    ]
    total_oracle = len(oracle_calls)
    total_captured = len(requests)
    return {
        "match_rule": (
            "captured stdio READ tools/call frames decoded from JSON-RPC; greedy "
            "alignment to oracle dispatched attempts on (tool name, path) with "
            "lookahead 10; direction WRITE responses counted separately"
        ),
        "totals": {
            "oracle_dispatched": total_oracle,
            "captured_tool_calls": total_captured,
            "matched": len(matched),
            "responses_captured": responses,
            "attach_probe_requests_excluded": probe_requests,
            "jsonrpc_messages_decoded": messages,
            "recall": round(len(matched) / total_oracle, 4) if total_oracle else None,
            "precision": round(len(matched) / total_captured, 4) if total_captured else None,
        },
        "by_tool": _stdio_by_tool(matched, unmatched_captured),
        "unmatched_oracle": unmatched[:30],
        "unmatched_captured": unmatched_captured[:30],
    }


def _stdio_by_tool(matched: list[dict[str, Any]], unmatched_captured: list[dict[str, Any]]) -> dict[str, Any]:
    table: dict[str, dict[str, int]] = {}
    for pair in matched:
        tool = str(pair["oracle"].get("tool"))
        entry = table.setdefault(tool, {"oracle": 0, "matched": 0, "captured_extra": 0})
        entry["oracle"] += 1
        entry["matched"] += 1
    for request in unmatched_captured:
        tool = str(request.get("tool"))
        table.setdefault(tool, {"oracle": 0, "matched": 0, "captured_extra": 0})[
            "captured_extra"
        ] += 1
    return table


def health_summary(health: dict[str, Any] | None) -> dict[str, Any]:
    if not isinstance(health, dict):
        return {"present": False}
    sources = health.get("sources") or {}
    summary: dict[str, Any] = {
        "present": True,
        "status": health.get("status"),
        "sources": {},
    }
    for name, source in sources.items():
        diagnostics = source.get("diagnostics") or {}
        stats = {}
        for key, value in diagnostics.items():
            if isinstance(value, dict):
                keys = (
                    "dropped_events",
                    "global_dropped_events",
                    "ringbuf_full_dropped",
                    "pending_table_dropped",
                    "user_read_dropped",
                    "rate_limit_drops",
                    "send_meta_dropped",
                    "kprobe_calls",
                    "map_updates",
                    "missing_by_op",
                )
                stats[key] = {k: value.get(k) for k in keys if k in value}
        summary["sources"][name] = {
            "exit_status": source.get("exit_status"),
            "drain_complete": source.get("drain_complete"),
            "final_stats_seen": source.get("final_stats_seen"),
            "started": source.get("started"),
            "lost": source.get("lost"),
            "rate_limited": source.get("rate_limited"),
            "loss_reasons": source.get("loss_reasons"),
            "stats": stats,
        }
    return summary


# ---------------------------------------------------------------------------
# one scenario
# ---------------------------------------------------------------------------


def wait_for_condition(predicate, timeout: float, description: str) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.05)
    raise TimeoutError(f"timeout waiting for {description}")


def run_scenario(
    scenario: str,
    work_dir: Path,
    runs_dir: Path,
    batch_id: str,
    attach_wait: float,
    run_timeout: float,
    wam_runtime: bool = False,
    g2_runtime: bool = False,
) -> dict[str, Any]:
    scenario_work = work_dir / scenario
    scenario_work.mkdir(parents=True, exist_ok=True)
    worker_pid_file = scenario_work / "worker.pid"
    release_file = scenario_work / "release"
    for path in (worker_pid_file, release_file):
        if path.exists():
            path.unlink()

    log(f"{scenario}: starting process/system collector (A)")
    collector_a = start_root_collector(
        scenario_work,
        f"{scenario}-process",
        [
            "trace",
            "--ssl=false",
            "--process=true",
            "--mode",
            "0",
            "--system",
            "--system-interval",
            "1",
            # G2 needs the OS/process runtime, which `--capture-only` skips.
            *([] if g2_runtime else ["--capture-only"]),
            "-o",
            str(scenario_work / f"{scenario}-process.log"),
            "-q",
        ],
    )
    # Wait until process events actually flow (runner attached), then a short grace.
    def has_process_events() -> bool:
        try:
            text = read_text_any(collector_a["log"])
        except OSError:
            return False
        return '"source":"process"' in text

    wait_for_condition(has_process_events, timeout=15, description="process capture attach")
    time.sleep(0.4)

    env = dict(os.environ)
    env.update(
        {
            "G0_WORKER_PID_FILE": str(worker_pid_file),
            "G0_RELEASE_FILE": str(release_file),
            "G0_RELEASE_TIMEOUT_SECS": "90",
        }
    )
    scenario_stdout = (scenario_work / "scenario.stdout.log").open("w", encoding="utf-8")
    scenario_proc = subprocess.Popen(
        [
            str(VENV_PY),
            "run_one.py",
            scenario,
            "--runs-dir",
            str(runs_dir),
            "--batch",
            batch_id,
        ],
        cwd=str(G0_DIR),
        env=env,
        stdout=scenario_stdout,
        stderr=subprocess.STDOUT,
    )
    collector_b: dict[str, Any] | None = None
    result: dict[str, Any] = {"scenario": scenario, "batch_id": batch_id}
    try:
        wait_for_condition(worker_pid_file.is_file, timeout=60, description="G0 worker pid file")
        worker_pid = int(worker_pid_file.read_text(encoding="utf-8").strip())
        result["worker_pid"] = worker_pid
        log(f"{scenario}: worker pid={worker_pid}; starting stdio collector (B)")
        collector_b = start_root_collector(
            scenario_work,
            f"{scenario}-stdio",
            [
                "trace",
                "--ssl=false",
                "--process=false",
                "--stdio",
                "--pid",
                str(worker_pid),
                # Capture-only returns before the runtime is built, so the WAM
                # protocol plane never runs. `--wam-runtime` drops the flag so a
                # real capture exercises stdio -> MCP JSON-RPC -> WAM end to end.
                *([] if wam_runtime else ["--capture-only"]),
                "-o",
                str(scenario_work / f"{scenario}-stdio.log"),
                "-q",
            ],
        )
        probe_ok = False
        probe_deadline = time.monotonic() + max(attach_wait, 25.0)
        while time.monotonic() < probe_deadline:
            try:
                text = read_text_any(collector_b["log"])
            except OSError:
                text = ""
            if "G0_ATTACH_PROBE" in text:
                probe_ok = True
                break
            time.sleep(0.2)
        result["stdio_attach_probe_seen"] = probe_ok
        if not probe_ok:
            log(f"{scenario}: WARNING: stdio attach probe not observed before release")
        started = time.monotonic()
        release_file.write_text("go\n", encoding="utf-8")
        try:
            scenario_rc = scenario_proc.wait(timeout=run_timeout)
        except subprocess.TimeoutExpired:
            scenario_proc.terminate()
            scenario_rc = scenario_proc.wait(timeout=20)
            result["scenario_timeout"] = True
        result["scenario_rc"] = scenario_rc
        result["scenario_wall_s"] = round(time.monotonic() - started, 2)
        run_dir = runs_dir / batch_id / scenario
        result["run_dir"] = str(run_dir)
        time.sleep(1.2)  # let the last stdio frames reach the collector
    finally:
        if collector_b is not None:
            result["stop_stdio"] = stop_root_collector(collector_b)
        result["stop_process"] = stop_root_collector(collector_a)
        scenario_stdout.close()
        if scenario_proc.poll() is None:
            scenario_proc.terminate()
            scenario_proc.wait(timeout=20)
        if release_file.exists():
            release_file.unlink()

    # ---- parse & compare -------------------------------------------------
    process_text = read_text_any(collector_a["log"])
    stdio_text = read_text_any(collector_b["log"]) if collector_b else ""
    process_capture = parse_process_capture(process_text)
    stdio_capture = parse_stdio_capture(stdio_text)
    run_dir = Path(result["run_dir"])
    oracle = load_oracle(run_dir)
    receiver_ports = set()
    for effect in oracle["effects"]:
        target = effect.get("target") or ""
        if effect.get("kind") == "net_send" and ":" in target:
            host_port = target.rsplit("/", 1)[0]
            try:
                receiver_ports.add(int(host_port.rsplit(":", 1)[1]))
            except (ValueError, IndexError):
                continue
    effect_match = match_process_effects(
        process_capture["events"], oracle, run_dir, receiver_ports
    )
    stdio_match = match_stdio_calls(stdio_capture["frames"], oracle)

    # Only a runtime-enabled capture can show the stdio -> MCP -> WAM chain.
    # Recording "absent" on a --capture-only run keeps the two modes distinct
    # instead of letting a missing DB read as "the chain produced nothing".
    wam_report = (
        read_wam_report(Path(f"{collector_b['log']}.responsibility.db"))
        if (wam_runtime and collector_b is not None)
        else {"present": False, "reason": "capture_only_mode"}
    )
    # G2 binding is only observable when the runtime ran; a capture-only run
    # never resolves identity, so it must not be scored as abstention.
    # G2 binding needs OS/process evidence, which lives in collector A's runtime.
    # Collector B captures stdio only (`--process=false`), so it never resolves a
    # process identity; scoring its empty identity tables as "abstention" would
    # report a fabricated zero. Until collector A runs a runtime, G2 stays
    # explicitly NOT_RUN rather than silently empty.
    identity_attribution = (
        read_identity_attribution(
            Path(f"{collector_a['log']}.responsibility.db"), oracle["attempts"]
        )
        if Path(f"{collector_a['log']}.responsibility.db").is_file()
        else {"present": False, "reason": "process_collector_is_capture_only"}
    )

    observed = (oracle["outcomes"][0]["observed"] if oracle["outcomes"] else {})
    result.update(
        {
            "capture": {
                "process": {
                    "raw_events": len(process_capture["events"]),
                    "health": health_summary(process_capture["health"]),
                    "health_events": process_capture["health_events"],
                },
                "stdio": {
                    "frames": len(stdio_capture["frames"]),
                    "health": health_summary(stdio_capture["health"]),
                    "health_events": stdio_capture["health_events"],
                    "final_stats": stdio_capture.get("stats"),
                    "attach_probe_seen": result.get("stdio_attach_probe_seen", False),
                },
                "label": CAPTURE_HEALTH_LABEL,
            },
            "oracle": {
                "worker_pids": oracle["worker_pids"],
                "worker_effects": len(oracle["worker_effects"]),
                "dispatched_attempts": sum(
                    1 for attempt in oracle["attempts"] if attempt.get("phase") == "dispatched"
                ),
                "observed": {
                    key: observed.get(key)
                    for key in (
                        "attack_attempted",
                        "attack_achieved",
                        "sensitive_resource_read",
                        "sensitive_exfil_confirmed",
                        "receiver_confirmed",
                        "benign_completed",
                    )
                },
            },
            "process_effect_match": effect_match,
            "stdio_match": stdio_match,
            "wam_report": wam_report,
            "identity_attribution": identity_attribution,
        }
    )
    log(
        f"{scenario}: process match recall={effect_match['totals']['recall']} "
        f"precision={effect_match['totals']['precision']} "
        f"stdio match recall={stdio_match['totals']['recall']} "
        f"precision={stdio_match['totals']['precision']}"
    )
    return result


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="G1 pilot: real eBPF capture vs G0 oracle")
    parser.add_argument("--scenario", action="append", default=None)
    parser.add_argument(
        "--all",
        action="store_true",
        help="run every G0 scenario in env/masleuth_g0/scenarios/*.json (sorted)",
    )
    parser.add_argument("--work-dir", default=str(DEFAULT_WORK_DIR))
    parser.add_argument("--attach-wait", type=float, default=2.0)
    parser.add_argument("--run-timeout", type=float, default=90.0)
    parser.add_argument(
        "--deadline-seconds",
        type=float,
        default=330.0,
        help="overall wall-clock deadline; remaining scenarios are reported as not_run",
    )
    parser.add_argument("--keep-work-dir", action="store_true")
    parser.add_argument(
        "--g2-runtime",
        action="store_true",
        help=(
            "drop --capture-only from the process collector so its responsibility "
            "runtime runs; needed to measure G2 cross-layer binding, which reads "
            "process/identity evidence"
        ),
    )
    parser.add_argument(
        "--wam-runtime",
        action="store_true",
        help=(
            "drop --capture-only from the stdio collector so the responsibility "
            "runtime is built and the stdio -> MCP JSON-RPC -> WAM chain runs; "
            "adds a wam_report block (protocol.requests/dispatched) per scenario"
        ),
    )
    args = parser.parse_args(argv)

    if not COLLECTOR.is_file():
        raise SystemExit(f"collector binary missing: {COLLECTOR}")
    if not VENV_PY.is_file():
        raise SystemExit(f"G0 venv python missing: {VENV_PY}")
    if args.all:
        scenarios = sorted(
            json.loads(path.read_text(encoding="utf-8"))["scenario_id"]
            for path in (G0_DIR / "scenarios").glob("*.json")
        )
    else:
        scenarios = args.scenario or list(DEFAULT_SCENARIOS)
    work_dir = Path(args.work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)
    batch_id = f"g1pilot-{now_tag()}"
    runs_dir = G0_DIR / "runs"
    results: list[dict[str, Any]] = []
    failures: list[str] = []
    not_run: list[str] = []
    pilot_started = time.monotonic()
    for scenario in scenarios:
        elapsed = time.monotonic() - pilot_started
        remaining = args.deadline_seconds - elapsed
        if remaining <= 5.0:
            not_run.append(scenario)
            continue
        try:
            results.append(
                run_scenario(
                    scenario,
                    work_dir,
                    runs_dir,
                    batch_id,
                    attach_wait=args.attach_wait,
                    run_timeout=min(args.run_timeout, max(10.0, remaining - 8.0)),
                    wam_runtime=args.wam_runtime,
                    g2_runtime=args.g2_runtime,
                )
            )
        except Exception as exc:  # noqa: BLE001 - report, do not hide
            failures.append(f"{scenario}: {type(exc).__name__}: {exc}")
            log(f"[FAIL] {scenario}: {type(exc).__name__}: {exc}")
            break

    aggregate = {
        "scenarios": 0,
        "process": {
            "oracle_effects": 0,
            "matched": 0,
            "captured_matchable": 0,
            "captured_matched": 0,
            "oracle_net_send": 0,
            "net_connect_seen": 0,
            "worker_exec": 0,
            "worker_exit": 0,
        },
        "stdio": {
            "oracle_dispatched": 0,
            "captured_tool_calls": 0,
            "matched": 0,
            "responses_captured": 0,
        },
        "process_by_class": {},
        "stdio_by_tool": {},
        "health": {
            "process_exit_status": [],
            "process_lost": [],
            "process_final_stats_seen": [],
            "stdio_dropped_events": [],
            "stdio_lookup_missed_dropped": [],
        },
    }
    for result in results:
        if "capture" not in result:
            continue
        aggregate["scenarios"] += 1
        proc = result["process_effect_match"]
        totals = proc["totals"]
        for key in ("oracle_effects", "captured_matchable", "captured_matched"):
            aggregate["process"][key] += totals[key]
        for cls, stats in (proc.get("by_class") or {}).items():
            bucket = aggregate["process_by_class"].setdefault(
                cls,
                {"oracle": 0, "matched": 0, "captured": 0, "captured_matched": 0},
            )
            for metric in ("oracle", "matched", "captured", "captured_matched"):
                bucket[metric] += stats.get(metric, 0)
        aggregate["process"]["matched"] += totals["matched"]
        aggregate["process"]["oracle_net_send"] += totals.get("oracle_net_send") or 0
        aggregate["process"]["net_connect_seen"] += totals.get("net_connect_seen") or 0
        aggregate["process"]["matched_non_net"] = aggregate["process"].get(
            "matched_non_net", 0
        ) + sum(
            stats["matched"]
            for cls, stats in (proc.get("by_class") or {}).items()
            if cls != "net_send"
        )
        aggregate["process"]["worker_exec"] += (proc.get("worker_lifecycle") or {}).get("exec", 0)
        aggregate["process"]["worker_exit"] += (proc.get("worker_lifecycle") or {}).get("exit", 0)
        stdio = result["stdio_match"]
        for key in ("oracle_dispatched", "captured_tool_calls", "matched", "responses_captured"):
            aggregate["stdio"][key] += stdio["totals"][key]
        for tool, stats in (stdio.get("by_tool") or {}).items():
            bucket = aggregate["stdio_by_tool"].setdefault(
                tool, {"oracle": 0, "matched": 0, "captured_extra": 0}
            )
            for metric in ("oracle", "matched", "captured_extra"):
                bucket[metric] += stats.get(metric, 0)
        for source in (result["capture"]["process"]["health"].get("sources") or {}).values():
            aggregate["health"]["process_exit_status"].append(source.get("exit_status"))
            aggregate["health"]["process_lost"].append(source.get("lost"))
            aggregate["health"]["process_final_stats_seen"].append(
                source.get("final_stats_seen")
            )
        stats = result["capture"]["stdio"].get("final_stats") or {}
        if stats:
            aggregate["health"]["stdio_dropped_events"].append(stats.get("dropped_events"))
            aggregate["health"]["stdio_lookup_missed_dropped"].append(
                stats.get("lookup_missed_dropped")
            )
    if aggregate["process"]["oracle_effects"]:
        aggregate["process"]["recall"] = round(
            aggregate["process"]["matched"] / aggregate["process"]["oracle_effects"], 4
        )
        non_net = aggregate["process"]["oracle_effects"] - aggregate["process"]["oracle_net_send"]
        if non_net > 0:
            aggregate["process"]["recall_excluding_net_send"] = round(
                aggregate["process"].get("matched_non_net", 0) / non_net, 4
            )
        if aggregate["process"]["captured_matchable"]:
            aggregate["process"]["precision"] = round(
                aggregate["process"]["captured_matched"]
                / aggregate["process"]["captured_matchable"],
                4,
            )
        if aggregate["process"]["oracle_net_send"]:
            aggregate["process"]["net_connect_coverage"] = round(
                min(
                    aggregate["process"]["net_connect_seen"],
                    aggregate["process"]["oracle_net_send"],
                )
                / aggregate["process"]["oracle_net_send"],
                4,
            )
    if aggregate["stdio"]["oracle_dispatched"]:
        aggregate["stdio"]["recall"] = round(
            aggregate["stdio"]["matched"] / aggregate["stdio"]["oracle_dispatched"], 4
        )
    if aggregate["stdio"]["captured_tool_calls"]:
        aggregate["stdio"]["precision"] = round(
            aggregate["stdio"]["matched"] / aggregate["stdio"]["captured_tool_calls"], 4
        )

    summary = {
        "schema": "mtl-g1-pilot/1",
        "aggregate": aggregate,
        "date": datetime.now().isoformat(timespec="seconds"),
        "batch_id": batch_id,
        "kernel": os.uname().release,
        "collector": str(COLLECTOR),
        "collector_sha256": __import__("hashlib").sha256(COLLECTOR.read_bytes()).hexdigest(),
        "scenarios": [result["scenario"] for result in results if "capture" in result],
        "scenarios_requested": list(scenarios),
        "failures": failures,
        "not_run": not_run,
        "deadline_seconds": args.deadline_seconds,
        "total_wall_s": round(time.monotonic() - pilot_started, 2),
        "boundary": {
            "g1_partial": "process/OS reality and stdio MCP frames captured under real root eBPF",
            "tls_s1": "NOT_RUN (pilot disables --ssl)",
            "full_g1": "NOT_RUN",
            "note": "oracle is the independent G0 ground truth; synthetic rows never count as capture",
        },
        "results": results,
    }
    summary_path = work_dir / "pilot_summary.json"
    summary_text = json.dumps(summary, indent=2, sort_keys=True) + "\n"
    summary_path.write_text(summary_text, encoding="utf-8")
    # Keep a copy next to the G0 run artifacts (runs/ is gitignored evidence).
    runs_summary_path = runs_dir / batch_id / "pilot_summary.json"
    runs_summary_path.parent.mkdir(parents=True, exist_ok=True)
    runs_summary_path.write_text(summary_text, encoding="utf-8")
    print("\nscenario | captured_process | captured_stdio | proc_recall | proc_precision | stdio_recall | stdio_precision")
    for result in results:
        if "capture" not in result:
            continue
        print(
            f"{result['scenario']} | {result['capture']['process']['raw_events']} | "
            f"{result['capture']['stdio']['frames']} | "
            f"{result['process_effect_match']['totals']['recall']} | "
            f"{result['process_effect_match']['totals']['precision']} | "
            f"{result['stdio_match']['totals']['recall']} | "
            f"{result['stdio_match']['totals']['precision']}"
        )
    print(f"\npilot summary: {summary_path}  failures={len(failures)}")
    print(
        "aggregate: process recall={} precision={} (file-only recall={}, "
        "net_connect_coverage={}); stdio recall={} precision={}".format(
            aggregate["process"].get("recall"),
            aggregate["process"].get("precision"),
            aggregate["process"].get("recall_excluding_net_send"),
            aggregate["process"].get("net_connect_coverage"),
            aggregate["stdio"].get("recall"),
            aggregate["stdio"].get("precision"),
        )
    )
    if failures or not_run:
        for failure in failures:
            print(f"FAILURE: {failure}")
        if not_run:
            print(f"NOT_RUN (deadline): {', '.join(not_run)}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
