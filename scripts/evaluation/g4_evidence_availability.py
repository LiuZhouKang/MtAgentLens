#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Why the root ranking loses: the attribution layer abstains on almost every claim.

`g4_root_audit` shows the frequency ranking scores root@1 = 0.227, below the 1/3
random floor, and `role_prior_is_convention` shows the role prior is a corpus
construction rule rather than a learned signal. This tool answers the next
question — *is there any behavioural evidence the ranking could have used?*

Measured 2026-11-19 over `compare/results/attribution/data/` (27,175 claims):

    root_unknown                    27,174   (99.997%)
    citation_unavailable            16,254   (59.8%)
    executor_identity_unavailable   10,018   (36.9%)

Every claim except one carries an explicit `root_unknown` abstention, and roughly
60% also cannot cite the evidence that would have justified a root. The ranking
therefore has no causal signal to consume: `root_counts` is derived from traceback
mention frequency, which is exactly the "activity, not origin" quantity that §92
showed to point the wrong way.

So G4's negative result is not a modelling failure that more samples would fix.
The data does not contain the evidence needed to identify a root, and the pipeline
says so — 27,174 times. Reporting this keeps a future reader from concluding that
a better ranking feature or a larger cohort would turn the result positive.

This tool reports availability only. It does not attempt attribution and does not
claim the abstentions are wrong; they may be the honest answer for this corpus.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

SCHEMA = "mtagentlens.g4-evidence-availability/1"
ROOT = Path(__file__).resolve().parents[2]


def availability_report(data_dir: Path) -> dict:
    """Report abstention rates, delegating the counting to the audit module.

    `g4_root_audit.evidence_availability` already walks the same claims; keeping a
    second implementation here would let the two drift, and a drift would show up as
    two different abstention rates for the same corpus.
    """
    try:
        from scripts.evaluation import g4_root_audit
    except ImportError:
        sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
        from scripts.evaluation import g4_root_audit

    # The audit takes the attribution root and appends `/data` itself.
    data_dir = Path(data_dir)
    attribution_root = data_dir.parent if data_dir.name == "data" else data_dir
    report = g4_root_audit.evidence_availability(attribution_root)
    if report.get("status") != "COMPUTED":
        return {"schema": SCHEMA, "status": "NO_DATA", "data_dir": str(data_dir)}
    share = report["root_unknown_share"]
    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "total_claims": report["total_claims"],
        "claims_with_root_unknown": report["claims_with_root_unknown"],
        "root_unknown_share": share,
        "abstention_codes": report["abstention_codes"],
        "verdict": (
            "ranking_has_no_causal_signal_to_consume"
            if share > 0.99
            else "some_claims_carry_a_root"
        ),
        "note": report["note"],
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--data",
        type=Path,
        default=ROOT / "compare" / "results" / "attribution" / "data",
    )
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = availability_report(args.data)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "status": report["status"],
                "total_claims": report.get("total_claims"),
                "root_unknown_share": report.get("root_unknown_share"),
                "verdict": report.get("verdict"),
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
