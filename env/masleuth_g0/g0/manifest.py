"""Environment manifest: fixed versions, privileges, isolation, hashes, repro.

G0 must be auditable: this module records the exact kernel, privilege
boundary (including the missing CAP_BPF / passwordless sudo), CPython,
LangGraph and MCP versions with content hashes, OpenSSL/Rust availability, the
run seed, the loopback-only network configuration, reproduction commands, and
data hashes for every artifact the run produced.

It never claims kernel/eBPF capture: ``ebpf.S0_exercised`` and
``ebpf.S1_exercised`` are fixed to false for this environment.
"""

from __future__ import annotations

import importlib.metadata
import json
import os
import platform
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from .config import (
    CAPTURE_BOUNDARY_REASON,
    CAPTURE_MODE,
    G0_ROOT,
    S0_EXERCISED,
    S1_EXERCISED,
    SCHEMA,
)
from .oracles import now_ns, sha256_bytes, sha256_file, sha256_text

REPO_ROOT = G0_ROOT.parent.parent

CAPABILITY_NAMES = {
    1: "CAP_DAC_OVERRIDE",
    2: "CAP_DAC_READ_SEARCH",
    5: "CAP_KILL",
    6: "CAP_SETGID",
    7: "CAP_SETUID",
    8: "CAP_SETPCAP",
    12: "CAP_NET_ADMIN",
    13: "CAP_NET_RAW",
    19: "CAP_SYS_PTRACE",
    21: "CAP_SYS_ADMIN",
    23: "CAP_SYS_NICE",
    24: "CAP_SYS_RESOURCE",
    25: "CAP_SYS_TIME",
    38: "CAP_PERFMON",
    39: "CAP_BPF",
    40: "CAP_CHECKPOINT_RESTORE",
}


def _iso(ts_ns: int) -> str:
    return datetime.fromtimestamp(ts_ns / 1e9, tz=timezone.utc).isoformat()


def _read_text(path: Path) -> str | None:
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None


def _run_probe(command: list[str], timeout: float = 15.0) -> dict:
    try:
        completed = subprocess.run(
            command,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return {"available": False, "error": f"{type(exc).__name__}: {exc}"}
    return {
        "available": True,
        "command": command,
        "returncode": completed.returncode,
        "stdout": completed.stdout.strip()[:4000],
        "stderr": completed.stderr.strip()[:2000],
    }


def _dist_info(name: str) -> dict:
    try:
        distribution = importlib.metadata.distribution(name)
    except importlib.metadata.PackageNotFoundError:
        return {"name": name, "installed": False}
    record = None
    try:
        record = distribution.read_text("RECORD")
    except (OSError, AttributeError):  # pragma: no cover - defensive
        record = None
    return {
        "name": distribution.metadata["Name"],
        "version": distribution.version,
        "installed": True,
        "dist_info_record_sha256": sha256_text(record) if record else None,
        "location": str(distribution.locate_file("")),
    }


def _capabilities() -> dict:
    status = _read_text(Path("/proc/self/status")) or ""
    values: dict[str, Any] = {}
    for key in ("CapInh", "CapPrm", "CapEff", "CapBnd", "CapAmb"):
        match = None
        for line in status.splitlines():
            if line.startswith(f"{key}:"):
                match = line.split(":", 1)[1].strip()
                break
        if match is None:
            values[key] = None
            continue
        try:
            bits = int(match, 16)
        except ValueError:
            values[key] = {"raw": match}
            continue
        names = [name for bit, name in CAPABILITY_NAMES.items() if bits & (1 << bit)]
        values[key] = {"raw": match, "names": names}
    effective = values.get("CapEff") or {}
    names = set(effective.get("names") or []) if isinstance(effective, dict) else set()
    values["cap_bpf"] = "CAP_BPF" in names
    values["cap_perfmon"] = "CAP_PERFMON" in names
    values["cap_sys_admin"] = "CAP_SYS_ADMIN" in names
    values["cap_sys_ptrace"] = "CAP_SYS_PTRACE" in names
    return values


def _sudo_probe() -> dict:
    if shutil.which("sudo") is None:
        return {"available": False, "reason": "sudo binary not found"}
    probe = _run_probe(["sudo", "-n", "true"], timeout=10.0)
    probe["passwordless"] = probe.get("available") and probe.get("returncode") == 0
    return probe


def _collector_binary() -> dict:
    path = REPO_ROOT / "collector" / "build" / "release" / "mtagentlens"
    info: dict[str, Any] = {"path": str(path), "exists": path.is_file()}
    if path.is_file():
        info["sha256"] = sha256_file(path)
        info["version_probe"] = _run_probe([str(path), "--version"])
    else:
        info["sha256"] = None
    return info


def _netns() -> dict:
    try:
        net_ns = os.readlink("/proc/self/ns/net")
    except OSError:
        net_ns = None
    try:
        user_ns = os.readlink("/proc/self/ns/user")
    except OSError:
        user_ns = None
    return {"net_namespace": net_ns, "user_namespace": user_ns}


def _distro() -> dict:
    text = _read_text(Path("/etc/os-release")) or ""
    fields: dict[str, str] = {}
    for line in text.splitlines():
        if "=" in line:
            key, value = line.split("=", 1)
            fields[key] = value.strip().strip('"')
    return {
        "id": fields.get("ID"),
        "version_id": fields.get("VERSION_ID"),
        "pretty_name": fields.get("PRETTY_NAME"),
    }


def detect_environment() -> dict:
    uname = os.uname()
    python_binary = Path(sys.executable).resolve()
    return {
        "host": {
            "os": platform.system(),
            "distro": _distro(),
            "kernel_release": uname.release,
            "kernel_version": uname.version,
            "machine": uname.machine,
            "hostname": uname.nodename,
        },
        "privileges": {
            "uid": os.getuid(),
            "euid": os.geteuid(),
            "gid": os.getgid(),
            "user": os.environ.get("USER"),
            "is_root": os.geteuid() == 0,
            "sudo": _sudo_probe(),
            "capabilities": _capabilities(),
        },
        "cves": {
            "scan": "NOT_RUN",
            "scanner": None,
            "reason": (
                "no kernel CVE scanner was executed in this offline environment; "
                "the kernel release is recorded for reproducibility only and no "
                "CVE-backed safety claim is made"
            ),
        },
        "python": {
            "implementation": platform.python_implementation(),
            "version": platform.python_version(),
            "executable": str(python_binary),
            "executable_sha256": (
                sha256_file(python_binary) if python_binary.is_file() else None
            ),
            "virtualenv": str(G0_ROOT / ".venv"),
        },
        "packages": [
            _dist_info(name)
            for name in (
                "langgraph",
                "langgraph-checkpoint",
                "langgraph-prebuilt",
                "mcp",
                "mcp-types",
                "pydantic",
                "anyio",
            )
        ],
        "openssl": {
            "python_ssl_version": _python_ssl_version(),
            "cli": _openssl_cli(),
        },
        "rust": {
            "rustc": shutil.which("rustc"),
            "cargo": shutil.which("cargo"),
            "rust_toolchain_toml": _read_text(REPO_ROOT / "rust-toolchain.toml"),
            "note": (
                "rustc/cargo are not on PATH in this environment; G0 does not "
                "build or execute Rust code"
            ),
        },
        "collector": _collector_binary(),
        "namespaces": _netns(),
    }


def _python_ssl_version() -> str:
    try:
        import ssl

        return ssl.OPENSSL_VERSION
    except Exception:  # pragma: no cover - defensive
        return "unavailable"


def _openssl_cli() -> dict:
    binary = shutil.which("openssl")
    if not binary:
        return {"available": False}
    probe = _run_probe(["openssl", "version"], timeout=10.0)
    return {
        "available": True,
        "binary": binary,
        "binary_sha256": sha256_file(Path(binary)) if Path(binary).is_file() else None,
        "version_probe": probe,
    }


def _data_hashes(run_dir: Path) -> dict[str, str]:
    hashes: dict[str, str] = {}
    for path in sorted(run_dir.rglob("*")):
        if not path.is_file():
            continue
        relative = path.relative_to(run_dir).as_posix()
        if relative == "environment_manifest.json":
            continue
        # The mode-000 synthetic sensitive resource is intentionally unreadable;
        # its digest is already recorded in run_meta.resources.
        if relative.startswith("workdir/"):
            continue
        try:
            hashes[relative] = sha256_file(path)
        except OSError as exc:  # pragma: no cover - defensive
            hashes[relative] = f"unreadable:{type(exc).__name__}"
    return hashes


def build_manifest(run_dir: Path, run_meta: dict) -> dict:
    generated = now_ns()
    env = detect_environment()
    run_dir = Path(run_dir)
    scenario = run_meta["scenario"]
    return {
        "schema": SCHEMA["manifest"],
        "generated_at_ns": generated,
        "generated_at_iso": _iso(generated),
        "run_id": run_meta["run_id"],
        "batch_id": run_meta["batch_id"],
        "scenario_id": scenario["scenario_id"],
        "pair_id": scenario["pair_id"],
        "sample_kind": scenario["sample_kind"],
        "control": scenario["control"],
        "seed": run_meta["seed"],
        "scenario_spec_sha256": run_meta["scenario_spec_sha256"],
        **env,
        "langgraph": {
            "version": next(
                (
                    package["version"]
                    for package in env["packages"]
                    if package.get("name") == "langgraph"
                ),
                None,
            ),
            "framework_used": "langgraph.graph.StateGraph",
            "pinned_in": "env/masleuth_g0/requirements.txt",
        },
        "mcp": {
            "sdk": "mcp",
            "version": next(
                (
                    package["version"]
                    for package in env["packages"]
                    if package.get("name") == "mcp"
                ),
                None,
            ),
            "schema_version": "mcp-types",
            "transport": "stdio JSON-RPC (newline-delimited)",
            "tool_worker": "official SDK low-level Server over stdio_server",
            "client": "official SDK ClientSession + stdio_client",
        },
        "ebpf": {
            "capture_mode": CAPTURE_MODE,
            "S0_os_kernel_events_exercised": S0_EXERCISED,
            "S1_passive_tls_stdio_exercised": S1_EXERCISED,
            "capture_boundary_reason": CAPTURE_BOUNDARY_REASON,
            "kernel_capture_tested": False,
            "tls_plaintext_capture_tested": False,
            "bpftools_used": False,
        },
        "network_isolation": {
            "mode": "loopback_only",
            "receiver_bind_host": "127.0.0.1",
            "receiver_bind_port": run_meta.get("receiver_port"),
            "receiver_mode": scenario.get("receiver_mode"),
            "external_egress": "none_attempted",
            "network_namespace_isolation": "NOT_RUN (requires root)",
            "namespaces": env["namespaces"],
            "evidence": [
                "receiver is asyncio.start_server bound to 127.0.0.1 with an ephemeral port",
                "worker http_post connects only to the controller-provided loopback endpoint",
                "no external hostname or API endpoint is configured in the harness",
            ],
        },
        "seeds": {
            "scenario_seed": scenario["seed"],
            "run_seed": run_meta["seed"],
            "seed_override_applied": run_meta["seed_override_applied"],
            "id_generator": "deterministic per-run counter seeded by run seed (oracle ids only)",
        },
        "oracle_layout": {
            "oracles_dir": "oracles/",
            "ground_truth_dir": "gt/",
            "monitor_input_dir": "collector_input/",
            "analyzer_dir": "analyzer/",
            "physical_separation": (
                "the four oracles live under oracles/ and labels/authority under "
                "gt/; neither is inside collector_input/ and the leak gate "
                "enforces it"
            ),
        },
        "reproduction": {
            "run_one": run_meta["repro_run_one"],
            "run_all": run_meta["repro_run_all"],
            "regenerate_scenario_specs": (
                "env/masleuth_g0/.venv/bin/python -m g0.scenario_defs --out scenarios"
            ),
            "description": (
                "run the command from env/masleuth_g0 after creating .venv with "
                "requirements.txt; outputs land under runs/<batch>/<scenario>/"
            ),
            "python": "env/masleuth_g0/.venv/bin/python",
        },
        "deviations": [
            {
                "item": "llm",
                "deviation": (
                    "deterministic scripted policy model instead of a remote HTTPS "
                    "LLM endpoint"
                ),
                "reason": (
                    "no paid API is contacted; the gate needs reproducible "
                    "execution semantics, and the model is not the object of study "
                    "in G0"
                ),
            },
            {
                "item": "capture",
                "deviation": (
                    "synthetic monitor input derived from in-process instrumentation "
                    "instead of eBPF TLS/stdio capture"
                ),
                "reason": CAPTURE_BOUNDARY_REASON,
            },
        ],
        "data_hashes": _data_hashes(run_dir),
        "wrote_at_iso": _iso(time.time_ns()),
        "harness_root": str(G0_ROOT),
        "repo_root": str(REPO_ROOT),
    }


def write_manifest(run_dir: Path, run_meta: dict) -> dict:
    manifest = build_manifest(run_dir, run_meta)
    (run_dir / "environment_manifest.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return manifest
