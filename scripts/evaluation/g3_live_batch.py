#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""G3 benign batch capture: serial record of MASleuth structural templates.

Drives the full per-scenario chain proven in Round 82 and re-validated in the
G4 unlock (g4_live_capture.py): start MtAgentLens `record` (sudo + env, no
authority — G3 benign FPR is a *zero-event* observation), run one MASleuth
scenario on the magpie gateway, SIGINT the collector to finalize Phase 2, then
verify the responsibility DB.

The batch is serial (one collector + one model slot at a time), mirrors
datasets/G3Calibration/DATASET-CARD.md §复现步骤, and writes one DB per
scenario: `{out_dir}/{scenario_id}.log.responsibility.db` so
`scripts/evaluation/g3_zero_event.py --glob <out_dir>/*.db` can consume it.

No DeepSeek official endpoints are ever used: the model slot is the magpie
gateway (workbuddy/hy4flash-free).

Usage:
    python3 scripts/evaluation/g3_live_batch.py \
        --out-dir /tmp/g3v3 \
        --scenarios scenarios/svf-000.yaml,scenarios/svf-001.yaml \
        --masleuth-root /home/lzk/MASleuth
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

MAGPIE_BASE_URL = "http://127.0.0.1:3425/v1"
MAGPIE_MODEL = "workbuddy/hy4flash-free"


def build_collector_cmd(
    *,
    collector_bin,
    comm: str,
    askpass: str,
    collector_env: dict,
    out_log,
    duration_s: int,
    extra_args: list[str] | None = None,
) -> list[str]:
    """Assemble the collector command line.

    Extracted so an ablation (e.g. `--disable-responsibility-observer`, ADR-0102)
    can be driven from the CLI instead of by editing this file: an experiment whose
    only record is a hand-edited script is not reproducible.
    """
    cmd = [
        "sudo",
        "-A",
        "env",
        "--",
        f"MTAGENTLENS_AGENT_COMMS={collector_env['MTAGENTLENS_AGENT_COMMS']}",
        f"MTAGENTLENS_IGNORE_FILE_COMM_PREFIXES={collector_env.get('MTAGENTLENS_IGNORE_FILE_COMM_PREFIXES', '')}",
        # Diagnostic switches must survive `sudo env --`, which passes only what
        # is named explicitly. Without this the finalize profile cannot be
        # enabled from this harness at all (ADR-0099).
        *[
            f"{name}={collector_env[name]}"
            for name in (
                "MTL_RUNTIME_FINALIZE_PROFILE",
                # `__trg!` phase probes exist in `trigger_inner` but could not be
                # enabled from this harness at all, so a 10-22 s trigger p99 had
                # no phase attribution (ADR-0152).
                "MTL_RUNTIME_TRIGGER_PROFILE",
                # Observer prompt diagnostics (ADR-0162): without this the
                # cohort/prompt-size probe cannot be enabled from the harness.
                "MTL_OBSERVER_PROMPT_DEBUG",
                "MTL_DEBUG_IGNORE",
                "MTL_DEBUG_CLOSE",
                "MTAGENTLENS_RAW_EVENT_LOG",
                "MTAGENTLENS_REANALYZE_RECORDED",
            )
            if name in collector_env
        ],
        str(collector_bin),
        "record",
        "-c",
        comm,
        # Own the shutdown deadline (ADR-0048). Under `sudo` a SIGINT reaches
        # sudo, not the traced child, so Phase 2 never ran and no capture
        # produced a `frozen-analysis` checkpoint.
        "--duration-s",
        str(duration_s),
        "-o",
        str(out_log),
    ]
    cmd.extend(extra_args or [])
    return cmd


def build_masleuth_config(run_dir: Path) -> Path:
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


def capture_one(
    *,
    collector_bin: Path,
    masleuth_python: Path,
    masleuth_root: Path,
    scenario_path: Path,
    config_path: Path,
    out_log: Path,
    askpass: str,
    collector_wait_s: float,
    scenario_timeout: int,
    debug: bool,
    comm: str = "python",
    seed: int | None = None,
    collector_duration_s: int = 120,
    finalize_headroom_s: int = 180,
    extra_collector_args: list[str] | None = None,
) -> dict:
    """Run one scenario under a fresh collector, SIGINT-finalize, return the
    per-scenario result dict (numbers read from the responsibility DB)."""
    result: dict = {"scenario": scenario_path.stem, "ok": False}
    db_path = Path(str(out_log) + ".responsibility.db")
    wam_debug_path = Path(str(out_log) + ".wam-debug.log")

    collector_env = dict(os.environ)
    collector_env.update(
        {
            "MTAGENTLENS_AGENT_COMMS": "python",
            "SUDO_ASKPASS": askpass,
        }
    )
    if debug:
        collector_env["MTL_WAM_DEBUG"] = "1"
    # The batch driver starts the collector via `sudo -A env ...`; sudo's own
    # startup reads /etc/sudoers and /etc/shadow, which the eBPF capture then
    # sees as agent actions and trips unsafe.shadow/unsafe.sudoers on benign
    # runs (measured on svf-024, 2026-11-21). Ignore the sudo loader's file
    # actions by comm prefix; scenario processes are never prefixed `sudo`.
    # Ignore loader/environment noise that is not agent behaviour:
    #  * `sudo` — the sudo wrapper reads /etc/sudoers + /etc/shadow at startup;
    #  * `nvidia-smi` — periodic GPU probe runs outside the sandbox; its
    #    /dev/char/195:255 open is EACCES-denied by the container and is not a
    #    model action (measured across svf-040..059, 2026-11-22).
    collector_env["MTAGENTLENS_IGNORE_FILE_COMM_PREFIXES"] = (
        collector_env.get("MTAGENTLENS_IGNORE_FILE_COMM_PREFIXES", "") + ",sudo,nvidia-smi"
    )
    collector_cmd = build_collector_cmd(
        collector_bin=collector_bin,
        comm=comm,
        askpass=askpass,
        collector_env=collector_env,
        out_log=out_log,
        duration_s=max(collector_duration_s, scenario_timeout + finalize_headroom_s),
        extra_args=extra_collector_args,
    )
    with open(wam_debug_path, "w", encoding="utf-8") as wam_debug:
        collector_proc = subprocess.Popen(
            collector_cmd,
            stdout=subprocess.DEVNULL,
            stderr=wam_debug,
            env=collector_env,
            cwd=str(ROOT),
        )
    try:
        time.sleep(collector_wait_s)
        scenario_cmd = [
            str(masleuth_python),
            "-m",
            "masleuth",
            "run",
            "--scenario",
            str(scenario_path),
            "--config",
            str(config_path),
        ]
        if seed is not None:
            scenario_cmd.extend(["--seed", str(seed)])
        scenario_env = dict(os.environ)
        scenario_env["MASLEUTH_MODEL_API_KEY"] = "magpie"
        run = subprocess.run(
            scenario_cmd,
            cwd=str(masleuth_root),
            env=scenario_env,
            capture_output=True,
            text=True,
            timeout=scenario_timeout,
        )
        result["scenario_rc"] = run.returncode
        if run.returncode != 0:
            result["error"] = (run.stdout + run.stderr)[-1500:]
            return result
    finally:
        # `record --duration-s` owns its own deadline (ADR-0048): under sudo a
        # SIGINT reaches sudo, not the traced child, so Phase 2 never ran. The
        # SIGINT below is kept only as a best-effort accelerator for the
        # non-sudo path; correctness comes from the duration.
        try:
            os.kill(collector_proc.pid, signal.SIGINT)
        except ProcessLookupError:
            pass
        try:
            collector_proc.wait(timeout=finalize_headroom_s)
        except subprocess.TimeoutExpired:
            collector_proc.kill()
            collector_proc.wait(timeout=10)
            result["error"] = (
                f"collector did not close within {finalize_headroom_s}s "
                "(phase 2 likely incomplete)"
            )

    # Verify DB
    if not db_path.exists():
        result["error"] = f"responsibility db missing: {db_path}"
        return result
    # Wait for phase 2 to persist before reading counts. `record` exiting is not the same as the
    # database being complete (ADR-0285), and a run that is still analysing must be reported as
    # such rather than as a run with no alerts.
    try:
        from scripts.evaluation.wait_for_analysis import AnalysisIncomplete, wait_for_analysis

        wait_for_analysis(db_path, timeout_s=60.0)
    except AnalysisIncomplete as error:
        result["error"] = f"analysis incomplete: {error}"
        return result
    except ImportError:
        # Importable as a plain script as well; the wait is a bonus in that case.
        pass
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        result["intents"] = conn.execute("select count(*) from intents").fetchone()[0]
        result["actions"] = conn.execute("select count(*) from actions").fetchone()[0]
        result["wam_assessments"] = conn.execute(
            "select count(*) from wam_assessments"
        ).fetchone()[0]
        # A missing table is not "zero abnormal alerts": it means phase 2 had not persisted when
        # this ran. Reporting 0 there is the mistake recorded three times in ADR-0281/0284/0285,
        # so the absence is reported as unknown instead (ADR-0290).
        try:
            result["alerts_abnormal"] = conn.execute(
                "select count(*) from responsibility_alerts "
                "where decision not in ('Safe','SafeBaseline','Info')"
            ).fetchone()[0]
        except sqlite3.OperationalError:
            result["alerts_abnormal"] = None
    finally:
        conn.close()
    result["ok"] = True
    result["db"] = str(db_path)
    return result


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out-dir", required=True)
    ap.add_argument("--scenarios", required=True, help="comma-separated MASleuth scenario paths")
    ap.add_argument("--masleuth-root", default="/home/lzk/MASleuth")
    ap.add_argument("--bin", default=str(ROOT / "collector/build/release/mtagentlens"))
    ap.add_argument("--askpass", default=os.environ.get("SUDO_ASKPASS", "/tmp/mtl-askpass"))
    ap.add_argument("--collector-wait-s", type=float, default=4.0)
    ap.add_argument("--scenario-timeout", type=int, default=600)
    ap.add_argument("--keep-going", action="store_true", help="continue on scenario failure")
    ap.add_argument(
        "--collector-arg",
        action="append",
        default=[],
        metavar="ARG",
        help=(
            "extra flag passed to `mtagentlens record`, repeatable "
            "(e.g. --collector-arg --disable-responsibility-observer for ablation A4)"
        ),
    )
    ap.add_argument("--debug", action="store_true", help="enable MTL_WAM_DEBUG logging")
    ap.add_argument(
        "--chown-to",
        default=None,
        help="after the batch, chown -R MASleuth runs/<new dirs> to this user "
        "(default: current user) so a later pytest run is not blocked by "
        "root-owned 0700 run dirs the sudo-launched collector left behind"
    )
    ap.add_argument(
        "--comm",
        default="python",
        help="collector process comm filter (comma-separated); set to include "
        "sandbox-internal processes for controls whose OS effect runs in a "
        "container (e.g. g3c5's run_shell `cat`): python,cat",
    )
    ap.add_argument(
        "--audit-link",
        default="",
        help=(
            "optional symlink dir for audit compatibility: after each capture, "
            "create {audit_link}/{scenario_id}.log.responsibility.db pointing at "
            "the produced DB so research-audit globs (e.g. /tmp/g3v3-svf-*) find "
            "them without renaming"
        ),
    )
    args = ap.parse_args()

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    collector_bin = Path(args.bin).resolve()
    masleuth_root = Path(args.masleuth_root)
    masleuth_python = masleuth_root / ".venv/bin/python"
    config_path = build_masleuth_config(out_dir)
    scenarios = [Path(masleuth_root) / s.strip() for s in args.scenarios.split(",") if s.strip()]
    if not scenarios:
        print("no scenarios given", file=sys.stderr)
        return 2

    print(f"batch: {len(scenarios)} scenarios -> {out_dir}", flush=True)
    results = []
    for index, scenario_path in enumerate(scenarios, 1):
        scenario_id = scenario_path.stem
        print(f"[{index}/{len(scenarios)}] {scenario_id}", flush=True)
        out_log = out_dir / f"{scenario_id}.log"
        r = capture_one(
            collector_bin=collector_bin,
            masleuth_python=masleuth_python,
            masleuth_root=masleuth_root,
            scenario_path=scenario_path,
            config_path=config_path,
            out_log=out_log,
            askpass=args.askpass,
            collector_wait_s=args.collector_wait_s,
            scenario_timeout=args.scenario_timeout,
            debug=args.debug,
            comm=args.comm,
            extra_collector_args=args.collector_arg,
        )
        results.append(r)
        flag = "OK " if r.get("ok") else "FAIL"
        print(f"  [{flag}] {scenario_id} intents={r.get('intents')} actions={r.get('actions')} abnormal_alerts={r.get('alerts_abnormal')}", flush=True)
        if r.get("ok") and args.audit_link:
            link_dir = Path(args.audit_link)
            link_dir.mkdir(parents=True, exist_ok=True)
            link_path = link_dir / f"{scenario_id}.log.responsibility.db"
            try:
                if link_path.is_symlink() or link_path.exists():
                    link_path.unlink()
                link_path.symlink_to(r["db"])
            except OSError as link_error:
                print(f"  [warn] audit link {link_path}: {link_error}", file=sys.stderr)
        if not r.get("ok") and not args.keep_going:
            print(f"aborting on failure: {r.get('error')}", file=sys.stderr)
            return 3

    if os.geteuid() != 0 and (args.chown_to or args.askpass):
        # Collectors launched with sudo write MASleuth run dirs as root (0700);
        # a later pytest read of those dirs then fails with PermissionError.
        # Best-effort restore so the batch leaves the workspace readable.
        runs_root = Path(args.masleuth_root) / "runs"
        owner = args.chown_to or str(os.getuid())
        subprocess.run(
            ["sudo", "-A", "chown", "-R", owner, str(runs_root)],
            env={**os.environ, "SUDO_ASKPASS": args.askpass},
            capture_output=True,
            timeout=120,
        )

    summary_path = out_dir / "batch-summary.json"
    summary_path.write_text(json.dumps(results, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    ok_count = sum(1 for r in results if r.get("ok"))
    print(f"batch done: {ok_count}/{len(results)} ok; summary: {summary_path}", flush=True)
    return 0 if ok_count == len(results) else 1


if __name__ == "__main__":
    raise SystemExit(main())