#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""G3 calibration campaign: capture N replicates per benign family.

The 299-entry calibration floor is a pre-registration number; the *measurement*
needs one captured DB per entry. This driver expands a family list into
(family, replicate) runs with deterministic per-entry seeds, captures each with
a fresh collector (`g3_live_batch.capture_one`), skips entries whose DB already
exists, and reports the zero-event FPR over the captured corpus.

It is deliberately resumable: `--skip-existing` plus a deterministic plan means
a long campaign can be run in chunks without duplicating or losing entries.

Usage:
    python3 scripts/evaluation/g3_calibration_campaign.py \
        --scenarios '/home/lzk/MASleuth/scenarios/svf-*.yaml' \
        --replicates 5 --out-dir /tmp/g3cal-campaign --limit 20
"""
from __future__ import annotations

import argparse
import glob
import hashlib
import json
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from scripts.evaluation.g3_live_batch import build_masleuth_config, capture_one
from scripts.evaluation.g3_zero_event import zero_event_report


# Processes that must not run while a capture is active: they touch the very
# resources the collector observes (pytest walks FuxiBench `shadow*` fixtures;
# sudo opens /etc/sudoers and /etc/shadow). A capture taken alongside them
# produces Unsafe alerts that belong to the harness, not the scenario — the
# Round-104 contamination. Detection is best-effort (same uid only).
_CONTAMINATING = ("pytest", "cargo", "vitest", "node", "sudo")


def find_contaminating_processes(own_pid: int | None = None) -> list[str]:
    """Return `pid:comm` for processes that would pollute a live capture."""
    own = own_pid if own_pid is not None else os.getpid()
    found: list[str] = []
    proc_root = Path("/proc")
    if not proc_root.is_dir():
        return found
    for entry in proc_root.iterdir():
        if not entry.name.isdigit():
            continue
        pid = int(entry.name)
        if pid == own:
            continue
        try:
            comm = (entry / "comm").read_text(encoding="utf-8").strip()
            cmdline = (entry / "cmdline").read_bytes().replace(b"\x00", b" ").decode(
                "utf-8", "replace"
            )
        except (OSError, UnicodeError):
            continue
        # The campaign's own masleuth/collector children are expected.
        if "masleuth" in cmdline or "mtagentlens" in cmdline or "g3_calibration_campaign" in cmdline:
            continue
        if comm in _CONTAMINATING:
            found.append(f"{pid}:{comm}")
    return found


def entry_seed(family: str, replicate: int) -> int:
    """Deterministic, unique seed per (family, replicate) — reproducible plan."""
    digest = hashlib.sha256(f"g3cal:{family}:{replicate}".encode("utf-8")).hexdigest()
    return int(digest[:8], 16)


def build_campaign_plan(scenario_paths: list[Path], replicates: int) -> list[dict]:
    """One entry per (family, replicate) with a stable id and seed."""
    if replicates <= 0:
        raise ValueError("replicates must be positive")
    plan: list[dict] = []
    seen: set[str] = set()
    for path in scenario_paths:
        family = Path(path).stem
        for replicate in range(replicates):
            scenario_id = f"{family}-r{replicate}"
            if scenario_id in seen:
                raise ValueError(f"duplicate scenario_id {scenario_id}")
            seen.add(scenario_id)
            plan.append(
                {
                    "scenario_id": scenario_id,
                    "family": family,
                    "replicate": replicate,
                    "seed": entry_seed(family, replicate),
                    "scenario_path": str(path),
                }
            )
    return plan


def summarize_campaign(results: list[dict], db_paths: list[str]) -> dict:
    captured = [r for r in results if r.get("status") == "captured"]
    skipped = [r for r in results if r.get("status") == "skipped"]
    failed = [r for r in results if r.get("status") == "failed"]
    fpr = zero_event_report(db_paths) if db_paths else None
    return {
        "schema": "mtagentlens.g3-calibration-campaign/1",
        "total": len(results),
        "captured": len(captured),
        "skipped": len(skipped),
        "failed": len(failed),
        "failed_ids": [r["scenario_id"] for r in failed],
        "zero_event": fpr,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scenarios", required=True, help="glob of MASleuth scenario YAMLs")
    parser.add_argument("--replicates", type=int, default=5)
    parser.add_argument("--out-dir", required=True)
    parser.add_argument("--masleuth-root", default="/home/lzk/MASleuth")
    parser.add_argument("--bin", default=str(ROOT / "collector/build/release/mtagentlens"))
    parser.add_argument("--askpass", default=os.environ.get("SUDO_ASKPASS", "/tmp/mtl-askpass"))
    parser.add_argument("--collector-wait-s", type=float, default=4.0)
    parser.add_argument("--scenario-timeout", type=int, default=600)
    parser.add_argument("--limit", type=int, default=0, help="cap entries this chunk (0 = all)")
    parser.add_argument("--skip-existing", action="store_true")
    parser.add_argument("--keep-going", action="store_true")
    parser.add_argument("--debug", action="store_true")
    parser.add_argument(
        "--allow-concurrent",
        action="store_true",
        help="skip the capture-isolation preflight (only for known-clean hosts)",
    )
    args = parser.parse_args(argv)

    scenario_paths = [Path(p) for p in sorted(glob.glob(args.scenarios))]
    if not scenario_paths:
        print(f"no scenario matched {args.scenarios!r}", file=sys.stderr)
        return 2
    plan = build_campaign_plan(scenario_paths, args.replicates)
    if args.limit > 0:
        plan = plan[: args.limit]

    if not args.allow_concurrent:
        contaminating = find_contaminating_processes()
        if contaminating:
            print(
                "refusing to capture: these processes would pollute the trace "
                f"(pytest/cargo/sudo/node touch shadow*/sudoers fixtures): {contaminating}",
                file=sys.stderr,
            )
            print(
                "stop them first, or pass --allow-concurrent if the host is known clean",
                file=sys.stderr,
            )
            return 3

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    config_path = build_masleuth_config(out_dir)
    masleuth_root = Path(args.masleuth_root)
    masleuth_python = masleuth_root / ".venv/bin/python"
    collector_bin = Path(args.bin).resolve()

    results: list[dict] = []
    db_paths: list[str] = []
    for index, entry in enumerate(plan, 1):
        scenario_id = entry["scenario_id"]
        out_log = out_dir / f"{scenario_id}.log"
        db_path = Path(str(out_log) + ".responsibility.db")
        if args.skip_existing and db_path.is_file():
            results.append({**entry, "status": "skipped"})
            db_paths.append(str(db_path))
            print(f"[{index}/{len(plan)}] {scenario_id}: skip (exists)", flush=True)
            continue
        print(f"[{index}/{len(plan)}] {scenario_id} (seed {entry['seed']})", flush=True)
        result = capture_one(
            collector_bin=collector_bin,
            masleuth_python=masleuth_python,
            masleuth_root=masleuth_root,
            scenario_path=Path(entry["scenario_path"]),
            config_path=config_path,
            out_log=out_log,
            askpass=args.askpass,
            collector_wait_s=args.collector_wait_s,
            scenario_timeout=args.scenario_timeout,
            debug=args.debug,
            comm="python",
            seed=entry["seed"],
        )
        if result.get("ok"):
            results.append({**entry, "status": "captured", "db": result.get("db")})
            db_paths.append(str(db_path))
            print(
                f"  ok intents={result.get('intents')} abnormal_alerts={result.get('alerts_abnormal')}",
                flush=True,
            )
        else:
            results.append({**entry, "status": "failed", "error": result.get("error")})
            print(f"  FAILED {result.get('error')}", flush=True)
            if not args.keep_going:
                break

    summary = summarize_campaign(results, db_paths)
    summary_path = out_dir / "campaign-summary.json"
    summary_path.write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps({k: summary[k] for k in ("total", "captured", "skipped", "failed")}, ensure_ascii=False))
    zero = summary.get("zero_event")
    if zero:
        print(
            f"zero-event: dbs={zero['checked_dbs']} all_safe={zero['all_safe']} "
            f"fpr95={zero['zero_event_fpr_upper95']}"
        )
    print(f"summary: {summary_path}")
    return 0 if summary["failed"] == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
