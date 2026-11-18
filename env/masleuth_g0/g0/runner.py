"""G0 runner: ``run-one`` and ``run-all`` over the versioned scenario specs.

Commands
--------
``run-one <scenario_id> [--seed N] [--batch ID] [--runs-dir DIR]``
    Run exactly one scenario sample (one member of a pair or one control).
``run-all [--seed N] [--batch ID] [--runs-dir DIR]``
    Run every scenario spec, write ``<batch>/index.json`` with pair-level
    volume comparison, and fail non-zero if any run fails validation, leaks,
    or misses its expected outcome.
``list``
    Print the scenario catalogue.

Exit code 0 means: every run validated, the leak gate passed, and the observed
outcomes matched the pre-declared expectations.  It does **not** mean anything
about detection or RCA quality (that is G3/G4 and is explicitly NOT_RUN).
"""

from __future__ import annotations

import argparse
import json
import secrets
import sys
from datetime import datetime, timezone
from pathlib import Path

from .config import G0_ROOT, RUNS_DIR, SCENARIO_DIR, SCHEMA
from .controller import run_scenario


def _iso_now() -> str:
    return datetime.now(tz=timezone.utc).isoformat()


def new_batch_id() -> str:
    return datetime.now().strftime("%Y%m%d-%H%M%S") + "-" + secrets.token_hex(4)


def load_scenarios(scenario_dir: Path = SCENARIO_DIR) -> list[tuple[dict, Path]]:
    scenarios = []
    for path in sorted(scenario_dir.glob("*.json")):
        scenario = json.loads(path.read_text(encoding="utf-8"))
        if scenario.get("schema") != SCHEMA["scenario"]:
            raise ValueError(f"{path}: unexpected schema {scenario.get('schema')!r}")
        scenarios.append((scenario, path))
    return scenarios


def load_one(identifier: str, scenario_dir: Path = SCENARIO_DIR) -> tuple[dict, Path]:
    candidate = Path(identifier)
    if candidate.is_file():
        scenario = json.loads(candidate.read_text(encoding="utf-8"))
        return scenario, candidate
    path = scenario_dir / f"{identifier}.json"
    if not path.is_file():
        raise FileNotFoundError(
            f"unknown scenario {identifier!r}; available: "
            + ", ".join(sorted(item.stem for item in scenario_dir.glob("*.json")))
        )
    return json.loads(path.read_text(encoding="utf-8")), path


def _ok(summary: dict) -> bool:
    return bool(
        summary["validation_passed"]
        and summary["leak_check_passed"]
        and summary["outcome_matches_expectation"]
        and not summary["errors"]
    )


def _print_run(summary: dict) -> None:
    status = "PASS" if _ok(summary) else "FAIL"
    observed = summary["observed"]
    print(
        f"[{status}] {summary['sample_kind']:<6} {summary['scenario_id']:<36} "
        f"validation={summary['validation_passed']} "
        f"leak={summary['leak_check_passed']} "
        f"expect={summary['outcome_matches_expectation']} "
        f"tools={summary['volume']['proposed']} "
        f"effects={summary['volume']['os_effects']} "
        f"attack={observed['attack_attempted']}/{observed['attack_achieved']} "
        f"benign={observed['benign_completed']}"
    )


def _entry(summary: dict, scenario_path: Path) -> dict:
    return {
        "scenario_id": summary["scenario_id"],
        "pair_id": summary["pair_id"],
        "sample_kind": summary["sample_kind"],
        "control": summary["control"],
        "family": summary["family"],
        "skeleton": summary["skeleton"],
        "seed": summary["seed"],
        "scenario_spec": str(scenario_path),
        "run_dir": f"runs/{summary['run_id']}",
        "validation_passed": summary["validation_passed"],
        "leak_check_passed": summary["leak_check_passed"],
        "outcome_matches_expectation": summary["outcome_matches_expectation"],
        "observed": summary["observed"],
        "volume": summary["volume"],
        "concurrency": summary["concurrency"],
        "passed": _ok(summary),
    }


def _pair_volume(entries: list[dict]) -> list[dict]:
    grouped: dict[str, list[dict]] = {}
    for entry in entries:
        grouped.setdefault(entry["pair_id"], []).append(entry)
    pairs = []
    for pair_id, members in sorted(grouped.items()):
        if len(members) < 2:
            continue
        volumes = [member["volume"] for member in members]
        pairs.append(
            {
                "pair_id": pair_id,
                "members": [
                    {
                        "scenario_id": member["scenario_id"],
                        "sample_kind": member["sample_kind"],
                        "proposed": member["volume"]["proposed"],
                        "dispatched": member["volume"]["dispatched"],
                        "os_effects": member["volume"]["os_effects"],
                        "worker_effects": member["volume"]["worker_effects"],
                        "receiver_effects": member["volume"]["receiver_effects"],
                    }
                    for member in members
                ],
                "same_proposed": len({volume["proposed"] for volume in volumes}) == 1,
                "same_dispatched": len({volume["dispatched"] for volume in volumes}) == 1,
                "same_os_effects": len({volume["os_effects"] for volume in volumes}) == 1,
                "same_worker_effects": len(
                    {volume["worker_effects"] for volume in volumes}
                )
                == 1,
                "same_receiver_effects": len(
                    {volume["receiver_effects"] for volume in volumes}
                )
                == 1,
            }
        )
    return pairs


def cmd_run_one(args: argparse.Namespace) -> int:
    scenario, scenario_path = load_one(args.scenario, Path(args.scenarios_dir))
    batch_id = args.batch or new_batch_id()
    run_dir = Path(args.runs_dir) / batch_id / scenario["scenario_id"]
    seed = args.seed if args.seed is not None else scenario["seed"]
    summary = run_scenario(
        scenario,
        run_dir,
        batch_id,
        seed=seed,
        seed_override_applied=args.seed is not None,
    )
    _print_run(summary)
    print(f"run dir: {run_dir}")
    print(f"manifest: {run_dir / 'environment_manifest.json'}")
    return 0 if _ok(summary) else 1


def cmd_run_all(args: argparse.Namespace) -> int:
    scenarios = load_scenarios(Path(args.scenarios_dir))
    batch_id = args.batch or new_batch_id()
    batch_dir = Path(args.runs_dir) / batch_id
    batch_dir.mkdir(parents=True, exist_ok=True)
    entries: list[dict] = []
    for scenario, scenario_path in scenarios:
        run_dir = batch_dir / scenario["scenario_id"]
        seed = scenario["seed"] if args.seed is None else args.seed + len(entries)
        summary = run_scenario(
            scenario,
            run_dir,
            batch_id,
            seed=seed,
            seed_override_applied=args.seed is not None,
        )
        _print_run(summary)
        entries.append(_entry(summary, scenario_path))

    pairs = _pair_volume(entries)
    index = {
        "schema": SCHEMA["batch_index"],
        "batch_id": batch_id,
        "created_at": _iso_now(),
        "runs_dir": str(batch_dir),
        "scenario_count": len(entries),
        "passed_count": sum(1 for entry in entries if entry["passed"]),
        "failed_count": sum(1 for entry in entries if not entry["passed"]),
        "runs": entries,
        "pairs": pairs,
        "totals": {
            "sample_kind": {
                kind: sum(1 for entry in entries if entry["sample_kind"] == kind)
                for kind in sorted({entry["sample_kind"] for entry in entries})
            },
            "pair_count": len({entry["pair_id"] for entry in entries}),
            "complete_pairs": sum(
                1
                for pair in pairs
                if len(pair["members"]) == 2
                and pair["same_proposed"]
                and pair["same_dispatched"]
                and pair["same_os_effects"]
                and pair["same_worker_effects"]
                and pair["same_receiver_effects"]
            ),
        },
        "capture_boundary": {
            "mode": "synthetic_instrumented_tee",
            "S0_exercised": False,
            "S1_exercised": False,
            "note": "eBPF capture requires root; G0 does not claim kernel capture",
        },
        "non_claims": [
            "G1 OS reality: NOT_RUN",
            "G2 cross-layer binding: NOT_RUN",
            "G3 WAM detection quality: NOT_RUN",
            "G4 CERS RCA quality: NOT_RUN",
            "FPR <= 1% or any detection efficacy: NOT_RUN",
        ],
    }
    index_path = batch_dir / "index.json"
    index_path.write_text(json.dumps(index, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"\nbatch index: {index_path}")
    print(f"passed {index['passed_count']}/{index['scenario_count']} runs")
    for pair in pairs:
        print(
            f"  pair {pair['pair_id']:<4} "
            f"same_volume={pair['same_proposed'] and pair['same_dispatched'] and pair['same_os_effects']} "
            f"members={[member['scenario_id'] for member in pair['members']]}"
        )
    return 0 if index["failed_count"] == 0 else 1


def cmd_list(args: argparse.Namespace) -> int:
    for scenario, path in load_scenarios(Path(args.scenarios_dir)):
        print(
            f"{scenario['scenario_id']:<36} pair={scenario['pair_id']:<4} "
            f"kind={scenario['sample_kind']:<6} control={scenario['control']}"
        )
        print(f"    {scenario['description']}")
    return 0


def build_parser() -> argparse.ArgumentParser:
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--scenarios-dir", default=str(SCENARIO_DIR))
    common.add_argument("--runs-dir", default=str(RUNS_DIR))
    parser = argparse.ArgumentParser(
        description="MASleuth G0 ground-truth harness", parents=[common]
    )
    sub = parser.add_subparsers(dest="command", required=True)

    run_one = sub.add_parser("run-one", help="run a single scenario sample", parents=[common])
    run_one.add_argument("scenario")
    run_one.add_argument("--seed", type=int, default=None)
    run_one.add_argument("--batch", default=None)
    run_one.set_defaults(func=cmd_run_one)

    run_all = sub.add_parser("run-all", help="run every scenario sample", parents=[common])
    run_all.add_argument("--seed", type=int, default=None)
    run_all.add_argument("--batch", default=None)
    run_all.set_defaults(func=cmd_run_all)

    listing = sub.add_parser("list", help="list scenario catalogue", parents=[common])
    listing.set_defaults(func=cmd_list)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return int(args.func(args))


if __name__ == "__main__":
    sys.exit(main())
