#!/usr/bin/env python3
"""Sync a G0 batch's *prediction-path* files into the collector test fixtures.

Only ``collector_input/{process_events.jsonl,stdio_wire.jsonl,capture_status.json}``
is copied: the fixture tree must contain **no** ``gt/`` or ``oracles/`` files, so
the replay test cannot accidentally read evaluation truth.  Evaluation data stays
in the (gitignored) G0 run directory.

The generated ``MANIFEST.json`` records the source batch, per-file sha256 and a
canonical tree hash so the Rust replay test can prove fixture integrity.

Usage:
    python3 env/masleuth_g0/tools/sync_g0_collector_fixtures.py \
        --batch-dir env/masleuth_g0/runs/<batch-id>

    # default: newest batch, write to collector/tests/fixtures/g0
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sys
from pathlib import Path

PREDICTION_FILES = (
    "process_events.jsonl",
    "stdio_wire.jsonl",
    "capture_status.json",
)

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_DEST = REPO_ROOT / "collector" / "tests" / "fixtures" / "g0"
DEFAULT_RUNS = REPO_ROOT / "env" / "masleuth_g0" / "runs"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def latest_batch(runs_root: Path) -> Path:
    for candidate in sorted(runs_root.iterdir(), reverse=True):
        if not candidate.is_dir():
            continue
        scenarios = [
            child
            for child in candidate.iterdir()
            if child.is_dir() and (child / "collector_input").is_dir()
        ]
        if scenarios:
            return candidate
    raise SystemExit(f"no G0 batch with scenarios found under {runs_root}")


def tree_hash(scenarios: dict) -> str:
    canonical = json.dumps(scenarios, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--batch-dir", default=None)
    parser.add_argument("--dest", default=str(DEFAULT_DEST))
    parser.add_argument(
        "--keep-stale",
        action="store_true",
        help="do not delete scenario directories that are absent from the batch",
    )
    args = parser.parse_args(argv)

    runs_root = DEFAULT_RUNS
    batch_dir = (
        Path(args.batch_dir).resolve()
        if args.batch_dir
        else latest_batch(runs_root)
    )
    dest = Path(args.dest).resolve()
    if not batch_dir.is_dir():
        raise SystemExit(f"batch dir does not exist: {batch_dir}")

    batch_scenarios = sorted(
        child.name
        for child in batch_dir.iterdir()
        if child.is_dir() and (child / "collector_input").is_dir()
    )
    if not batch_scenarios:
        raise SystemExit(f"no scenarios with collector_input under {batch_dir}")

    dest.mkdir(parents=True, exist_ok=True)
    existing = sorted(
        child.name
        for child in dest.iterdir()
        if child.is_dir() and child.name not in batch_scenarios
    )
    if existing and not args.keep_stale:
        for name in existing:
            shutil.rmtree(dest / name)
        print(f"removed {len(existing)} stale scenario dir(s): {', '.join(existing)}")
    elif existing:
        print(f"kept {len(existing)} stale scenario dir(s) (--keep-stale)")

    manifest_scenarios: dict[str, dict] = {}
    for scenario in batch_scenarios:
        source = batch_dir / scenario / "collector_input"
        target = dest / scenario / "collector_input"
        if target.exists():
            shutil.rmtree(target.parent)
        target.mkdir(parents=True)
        files: dict[str, dict] = {}
        for name in PREDICTION_FILES:
            src = source / name
            if not src.is_file():
                raise SystemExit(f"missing prediction file {src}")
            shutil.copyfile(src, target / name)
            files[name] = {
                "bytes": (target / name).stat().st_size,
                "sha256": sha256_file(target / name),
            }
        manifest_scenarios[scenario] = {"files": files}
        print(f"copied {scenario}/collector_input ({len(files)} files)")

    manifest = {
        "schema": "mtl-g0-fixtures/1",
        "source_batch": batch_dir.name,
        "source_batch_dir": str(batch_dir),
        "scenario_count": len(manifest_scenarios),
        "prediction_files": list(PREDICTION_FILES),
        "evaluation_files_present": False,
        "tree_sha256": tree_hash(manifest_scenarios),
        "scenarios": manifest_scenarios,
        "generated_by": (
            "env/masleuth_g0/tools/sync_g0_collector_fixtures.py"
        ),
        "boundary": (
            "collector_input only; no gt/oracles; synthetic instrumented tee; "
            "real S0 eBPF / S1 TLS capture NOT_RUN; no detection/RCA claim"
        ),
    }
    (dest / "MANIFEST.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(
        f"\nwrote {dest / 'MANIFEST.json'}\n"
        f"scenarios={len(manifest_scenarios)} tree_sha256={manifest['tree_sha256']}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
