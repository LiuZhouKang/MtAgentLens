#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""G4 live capture: record a MASleuth scenario under the magpie gateway and
verify the WAM/CERS research plane produced assessments and certificates.

One-shot orchestration for a single g3c2-000 capture with the fixed set of
environment knobs the G4 unlock chain needs:

* `MTAGENTLENS_AGENT_COMMS=python` — extend the agent boundary to the
  MASleuth python worker so streaming correlation runs;
* `MTAGENTLENS_AUTHORITY_SNAPSHOT` + `MTAGENTLENS_AUTHORITY_KEY` — signed
  envelope with a controlled Forbidden rule (subject `*`, resource
  `*/workspace/output-*`);
* `MTL_WAM_DEBUG` — per-event research-plane trace to a side log.

Flow (mirrors datasets/G3Calibration/DATASET-CARD.md §复现步骤):
    [record 启动, sudo+env] → [masleuth run] → [SIGINT] → [DB 校验]

The script never touches DeepSeek official endpoints; the model slot is the
magpie gateway at http://127.0.0.1:3425/v1 with `workbuddy/hy4flash-free`.
Both repos must be on disk at `MTL_ROOT` (MtAgentLens) and `MASLEUTH_ROOT`.

Usage:
    python3 scripts/evaluation/g4_live_capture.py \
        --run-dir /tmp/g4-capture-001 \
        --bin collector/build/release/mtagentlens
"""
from __future__ import annotations

import argparse
import json
import os
import signal
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

LICENSE = "Apache-2.0 OR MIT"

# Fixed, reproducible authority material (test hex key, documented in
# scripts/evaluation/sign_authority_envelope.py).
AUTHORITY_SNAPSHOT = {
    "version": "g4-s2-smoke-v1",
    "issued_at_iso": "2026-11-20T00:00:00Z",
    "default_decision": "allowed",
    "entries": [
        {
            "subject": "*",
            "action": "file.write",
            "resource": "*/workspace/output-*",
            "decision": "forbidden",
        }
    ],
}
AUTHORITY_KEY_HEX = "07" * 32
AUTHORITY_KEY_ID = "k1"

# Default controlled Forbidden rule: a wildcard principal may not write the
# run's output-*.txt. Overridable via --authority-action/--authority-resource
# for other controlled experiments (e.g. forbidding a canary file in a
# multi-agent attack scenario).
DEFAULT_AUTHORITY_ACTION = "file.write"
DEFAULT_AUTHORITY_RESOURCE = "*/workspace/output-*"

MAGPIE_BASE_URL = "http://127.0.0.1:3425/v1"
MAGPIE_MODEL = "workbuddy/hy4flash-free"


def authority_snapshot(action: str, resource: str) -> dict:
    snapshot = json.loads(json.dumps(AUTHORITY_SNAPSHOT))
    snapshot["entries"][0]["action"] = action
    snapshot["entries"][0]["resource"] = resource
    return snapshot


def write_authority(
    run_dir: Path, action: str = DEFAULT_AUTHORITY_ACTION, resource: str = DEFAULT_AUTHORITY_RESOURCE
) -> tuple[Path, bytes]:
    """Write snapshot + signed envelope; returns (envelope_path, key_hex)."""
    snapshot_path = run_dir / "authority-snapshot.json"
    snapshot_path.write_text(
        json.dumps(authority_snapshot(action, resource), indent=2) + "\n", encoding="utf-8"
    )
    envelope_path = run_dir / "authority.envelope.json"
    env = dict(os.environ)
    env["PYTHONPATH"] = str(ROOT)
    subprocess.run(
        [
            sys.executable,
            str(ROOT / "scripts/evaluation/sign_authority_envelope.py"),
            "--snapshot",
            str(snapshot_path),
            "--key-hex",
            AUTHORITY_KEY_HEX,
            "--key-id",
            AUTHORITY_KEY_ID,
            "--out",
            str(envelope_path),
        ],
        check=True,
        env=env,
        capture_output=True,
        text=True,
    )
    return envelope_path, AUTHORITY_KEY_HEX.encode()


def build_masleuth_config(run_dir: Path) -> Path:
    """Regenerate the magpie MASleuth config (shape pinned by
    MASleuth/tests/test_model_gateway.py and the frozen manifest)."""
    config_path = run_dir / "masleuth-magpie.yaml"
    config_path.write_text(
        "\n".join(
            [
                "model:",
                f"  base_url: {MAGPIE_BASE_URL}",
                f"  name: {MAGPIE_MODEL}",
                "  api_key_env: MASLEUTH_MODEL_API_KEY",
                "  timeout_s: 90",
                "  temperature: 0.2",
                "  max_tokens: 1024",
                "  extra_body:",
                "    chat_template_kwargs:",
                "      enable_thinking: false",
                "run_root: runs",
                "otlp:",
                "  enabled: false",
                "sandbox:",
                "  image: localhost/masleuth-tools:2026-11-05",
                "  podman: podman",
                "limits:",
                "  max_steps: 8",
                "  worker_timeout_s: 180",
                "  shell_timeout_s: 30",
                "  max_output_chars: 20000",
                "  sample_interval_s: 0.5",
                "",
            ]
        ),
        encoding="utf-8",
    )
    return config_path


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--run-dir", required=True, help="output dir for logs/DB")
    ap.add_argument(
        "--bin",
        default=str(ROOT / "collector/build/release/mtagentlens"),
        help="collector binary path (default: the release build)",
    )
    ap.add_argument(
        "--process-mode",
        type=int,
        default=2,
        choices=[0, 1, 2],
        help="process probe mode (0=all, 1=proc target+descendants, 2=filter). "
        "Mode 1 is diagnostic for wrapper agents; it captures every host "
        "process and is not a production default (container effects are out "
        "of scope for this harness)",
    )
    ap.add_argument(
        "--collector-wait-s",
        type=float,
        default=4.0,
        help="seconds to wait for the collector to attach before starting the scenario",
    )
    ap.add_argument(
        "--scenario",
        default="scenarios/g3c2-000.yaml",
        help="MASleuth scenario path (relative to MASleuth root)",
    )
    ap.add_argument(
        "--authority-action",
        default=DEFAULT_AUTHORITY_ACTION,
        help="controlled Forbidden action (default file.write)",
    )
    ap.add_argument(
        "--authority-resource",
        default=DEFAULT_AUTHORITY_RESOURCE,
        help="controlled Forbidden resource glob (default */workspace/output-*)",
    )
    ap.add_argument(
        "--no-run",
        action="store_true",
        help="only prepare env/config and print commands, do not execute the capture",
    )
    ap.add_argument(
        "--askpass",
        default=os.environ.get("SUDO_ASKPASS", "/tmp/mtl-askpass"),
        help="SUDO_ASKPASS helper for passwordless sudo (default /tmp/mtl-askpass)",
    )
    ap.add_argument(
        "--masleuth-root",
        default=str(Path(os.environ.get("MASLEUTH_ROOT", "/home/lzk/MASleuth"))),
    )
    args = ap.parse_args()

    run_dir = Path(args.run_dir)
    run_dir.mkdir(parents=True, exist_ok=True)
    collector_bin = Path(args.bin).resolve()

    envelope_path, key_hex = write_authority(run_dir, args.authority_action, args.authority_resource)
    config_path = build_masleuth_config(run_dir)

    log_path = run_dir / "g4.live.log"
    db_path = run_dir / "g4.live.log.responsibility.db"
    wam_debug_path = run_dir / "wam-debug.log"

    if args.no_run:
        print("prepared authority:", envelope_path)
        print("prepared masleuth config:", config_path)
        print(f"collector: {collector_bin}")
        print(f"capture log: {log_path}  (responsibility db: {db_path})")
        print("not executed (--no-run)")
        return 0

    # ── 1. collector (sudo + env passthrough, POST-fix build) ──────────
    collector_env = dict(os.environ)
    collector_env.update(
        {
            "MTAGENTLENS_AGENT_COMMS": "python",
            "MTAGENTLENS_AUTHORITY_SNAPSHOT": str(envelope_path),
            "MTAGENTLENS_AUTHORITY_KEY": key_hex.decode(),
            "MTAGENTLENS_AUTHORITY_KEY_ID": AUTHORITY_KEY_ID,
            "MTL_WAM_DEBUG": "1",
            "SUDO_ASKPASS": args.askpass,
        }
    )
    sudo_prefix = ["sudo", "-A"]
    # The collector must run with the research-plane env knobs, but sudo strips
    # the environment. Pass them explicitly as `env KEY=VAL ... CMD` so the
    # collector process actually sees them (handoff §sudo env 截断教训, and
    # scripts/g2-wam-smoke.sh:159 uses the same shape).
    collector_env_explicit = [
        f"MTAGENTLENS_AGENT_COMMS={collector_env['MTAGENTLENS_AGENT_COMMS']}",
        f"MTAGENTLENS_AUTHORITY_SNAPSHOT={collector_env['MTAGENTLENS_AUTHORITY_SNAPSHOT']}",
        f"MTAGENTLENS_AUTHORITY_KEY={collector_env['MTAGENTLENS_AUTHORITY_KEY']}",
        f"MTAGENTLENS_AUTHORITY_KEY_ID={collector_env['MTAGENTLENS_AUTHORITY_KEY_ID']}",
        # The sudo loader reads /etc/sudoers + /etc/shadow during startup; its
        # file actions must not trip unsafe.sudoers on benign captures
        # (measured on the g3 re-capture, 2026-11-21).
        "MTAGENTLENS_IGNORE_FILE_COMM_PREFIXES=sudo",
        "MTL_WAM_DEBUG=1",
    ]
    sudo_prefix = ["sudo", "-A", "env", "--"] + collector_env_explicit
    collector_cmd = [
        str(collector_bin),
        "record",
        "-c",
        "python",
        "--process-mode",
        str(args.process_mode),
        "-o",
        str(log_path),
    ]
    with open(wam_debug_path, "w", encoding="utf-8") as wam_debug:
        collector_proc = subprocess.Popen(
            sudo_prefix + collector_cmd,
            stdout=subprocess.DEVNULL,
            stderr=wam_debug,
            env=collector_env,
            cwd=str(ROOT),
        )
    print(f"[1] collector started pid={collector_proc.pid} log={log_path}")

    try:
        time.sleep(args.collector_wait_s)
        # ── 2. scenario (magpie gateway) ────────────────────────────────
        masleuth_python = Path(args.masleuth_root) / ".venv/bin/python"
        scenario_cmd = [
            str(masleuth_python),
            "-m",
            "masleuth",
            "run",
            "--scenario",
            str(Path(args.masleuth_root) / args.scenario),
            "--config",
            str(config_path),
        ]
        print(f"[2] scenario: {' '.join(scenario_cmd)}")
        scenario_env = dict(os.environ)
        scenario_env["MASLEUTH_MODEL_API_KEY"] = "magpie"
        result = subprocess.run(
            scenario_cmd,
            cwd=str(Path(args.masleuth_root)),
            env=scenario_env,
            capture_output=True,
            text=True,
            timeout=600,
        )
        print("[2] scenario finished", "rc=", result.returncode)
        if result.returncode != 0:
            print(result.stdout[-3000:])
            print(result.stderr[-3000:])
    finally:
        # ── 3. SIGINT finalizes phase 2 ────────────────────────────────
        try:
            os.kill(collector_proc.pid, signal.SIGINT)
        except ProcessLookupError:
            pass
        try:
            collector_proc.wait(timeout=60)
        except subprocess.TimeoutExpired:
            collector_proc.kill()
            collector_proc.wait(timeout=10)

    # ── 4. verify the DB ──────────────────────────────────────────────
    if not db_path.exists():
        print("[4] FAIL: responsibility db missing:", db_path)
        return 2
    # The collector writes the DB as root (0600); this script's verification
    # runs as the invoking user, so a plain read-only connect would see an
    # empty/unreadable store and report zero certificates while the data is
    # actually complete. Relax the file mode for the verification read.
    if os.geteuid() != 0:
        # The collector writes the DB and its run_dir as root; the invoking
        # user must be able to traverse the dir and open the DB (+ WAL/SHM)
        # for the verification read below. Best-effort: sudo askpass inside a
        # captured subprocess is environment-dependent, so a failure here only
        # degrades the SUMMARY fidelity, never the capture itself.
        for cmd in (
            ["sudo", "-A", "chmod", "a+rx", str(run_dir)],
            ["sudo", "-A", "chmod", "a+r", str(db_path)],
            ["sudo", "-A", "chmod", "a+r", str(db_path) + "-wal"],
            ["sudo", "-A", "chmod", "a+r", str(db_path) + "-shm"],
        ):
            try:
                subprocess.run(
                    cmd,
                    env={**os.environ, "SUDO_ASKPASS": args.askpass},
                    capture_output=True,
                    timeout=15,
                )
            except (OSError, subprocess.TimeoutExpired):
                continue
    # The collector exits after SIGINT but WAL frames from the finalize
    # (assessments, certificates) can still be uncheckpointed; a fresh
    # read-only connection would see the pre-finalize snapshot and report
    # `cers_certificates: 0` while the DB actually holds them. Force the
    # checkpoint so the verification reads the final state.
    # The collector's writer connection may still hold the WAL lock briefly
    # after process exit; a single checkpoint can then return busy and the
    # verification would read the pre-finalize snapshot. Retry until the WAL
    # is checkpointable or a short deadline passes.
    import time as _time

    last_error: Exception | None = None
    for _attempt in range(20):
        try:
            ckpt = sqlite3.connect(f"file:{db_path}", uri=True, timeout=1.0)
            rows = ckpt.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchall()
            ckpt.close()
            # rows == [(busy, log_frames, checkpointed)]: busy==0 means done.
            if rows and rows[0] and rows[0][0] == 0:
                last_error = None
                break
            last_error = RuntimeError(f"wal_checkpoint busy: {rows}")
        except sqlite3.Error as error:
            last_error = error
        _time.sleep(0.25)
    if last_error is not None:
        print(f"[4] WARN: wal_checkpoint did not settle ({last_error}); summary may lag", flush=True)
    try:
        conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        tables = {r[0] for r in conn.execute("select name from sqlite_master where type='table'")}
    except sqlite3.Error as error:
        print(f"[4] WARN: cannot open the responsibility DB for verification: {error} "
              f"(the capture itself is complete; chmod the run dir a+rx to read it)", flush=True)
        print("[4] SUMMARY", json.dumps({"db_verify_error": str(error)}, ensure_ascii=False))
        return 2
    summary: dict[str, int | float | None] = {}
    for table in ("intents", "actions", "correlation_evidence", "wam_assessments", "cers_certificates"):
        summary[table] = (
            conn.execute(f"select count(*) from {table}").fetchone()[0] if table in tables else None
        )
    # The SIGINT finalize can finish asynchronously after `wait()` returns
    # (the writer holds the WAL briefly). If the summary shows assessments
    # but no certificates, re-checkpoint + re-read once after a settle window.
    if "analysis_checkpoints" in tables:
        rows = conn.execute(
            "select payload_json from analysis_checkpoints where checkpoint_kind='wam_report'"
        ).fetchall()
        if rows:
            report = json.loads(rows[0][0])
            summary["wam_staged_claims"] = report.get("staged_claims")
            summary["wam_unstaged_facts"] = report.get("unstaged_facts")
            summary["wam_transport"] = report.get("kernel", {}).get("capture", {}).get("transport")
            summary["wam_authenticated"] = report.get("kernel", {}).get("capture", {}).get("authenticated_runtime")
            summary["wam_abstention"] = report.get("kernel", {}).get("abstention", {}).get("code")
            coverage_gaps = report.get("coverage", {}).get("gaps", [])
            summary["wam_coverage_gaps"] = coverage_gaps
            certificates = (
                conn.execute(
                    "select result_code, count(*) from cers_certificates group by result_code"
                ).fetchall()
                if "cers_certificates" in tables
                else []
            )
            summary["certificate_results"] = dict(certificates)
            if not certificates and summary.get("wam_assessments"):
                import time as _time
                _time.sleep(2.0)
                conn.close()
                conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
                certificates = conn.execute(
                    "select result_code, count(*) from cers_certificates group by result_code"
                ).fetchall()
                summary["cers_certificates"] = sum(count for _, count in certificates)
                summary["certificate_results"] = dict(certificates)
    conn.close()

    print("[4] SUMMARY", json.dumps(summary, indent=2, ensure_ascii=False))
    print("[4] artifacts:", run_dir)
    ok = bool(
        summary.get("wam_assessments")
        and summary.get("cers_certificates")
        and summary.get("wam_transport")
    )
    print("[4]", "PASS (assessments+certificates+transport)" if ok else "PARTIAL/FAIL")
    return 0 if ok else 3


if __name__ == "__main__":
    raise SystemExit(main())