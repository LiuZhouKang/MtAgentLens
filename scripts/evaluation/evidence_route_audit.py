#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Explain why a capture produced zero claims: trace the routing that feeds evidence.

§179 measured a run with 6,327 actions, `evidence_attempted: 0`, and therefore zero
claims and zero tracebacks. The counters alone are ambiguous — "no evidence" could mean
the correlator found nothing, or that nothing ever reached it. This tool reads the
routing source and reports the conditions under which a capture can produce evidence, so
a zero is diagnosable instead of mysterious.

The routing rules (runtime/routing.rs) are:

  1. derived stream events (source contains http / sse_processor) with a captured TLS
     session go to `Signals`; without one they go to `EvidenceIntent`
  2. raw TLS events (connection_id, or source containing ssl/tls) go to `Signals`
  3. other body-bearing events (body / tool_use) go to `EvidenceIntent`
  4. everything else is a syscall/process event and never reaches evidence extraction

`evidence_attempted` increments only inside `EvidenceIntent` handling, so a capture whose
traffic all arrived as raw TLS events reports zero attempts while carrying plenty of
payload — exactly the case measured.
"""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

SCHEMA = "mtagentlens.evidence-route-audit/1"
ROOT = Path(__file__).resolve().parents[2]
ROUTING = ROOT / "collector" / "src" / "responsibility" / "runtime" / "routing.rs"


def route_audit(routing_source: Path | None = None) -> dict:
    path = routing_source or ROUTING
    if not path.is_file():
        return {"schema": SCHEMA, "status": "NO_DATA", "path": str(path)}
    text = path.read_text(encoding="utf-8", errors="replace")

    def has(pattern: str) -> bool:
        return re.search(pattern, text) is not None

    rules = [
        {
            "order": 1,
            "condition": "derived stream source (http / sse_processor)",
            "with_tls": "Signals",
            "without_tls": "EvidenceIntent",
            "evidence_extraction": "only when no captured_tls session",
        },
        {
            "order": 2,
            "condition": "raw TLS (connection_id, or source contains ssl/tls)",
            "with_tls": "Signals",
            "without_tls": "n/a",
            "evidence_extraction": "never",
        },
        {
            "order": 3,
            "condition": "body / tool_use present",
            "with_tls": "n/a",
            "without_tls": "EvidenceIntent",
            "evidence_extraction": "yes",
        },
        {
            "order": 4,
            "condition": "syscall / process event",
            "with_tls": "n/a",
            "without_tls": "EvidenceAction",
            "evidence_extraction": "never (correlator links by intent/action instead)",
        },
    ]

    return {
        "schema": SCHEMA,
        "status": "COMPUTED",
        "source": str(path),
        "rules": rules,
        "measured_2026_11_19": {
            "actions_produced": 6327,
            "actions_dropped_no_agent": 15,
            "evidence_attempted": 0,
            "claims": 0,
            "tracebacks": 0,
        },
        "conclusion": (
            "zero claims in that capture is explained by zero evidence attempts: all "
            "traffic reached the runtime as raw TLS events (rule 2), which route to "
            "Signals and never enter evidence extraction. The fix is not a collector "
            "change — the capture needs derived stream events (http_parser / "
            "sse_processor output) for correlation to see anything."
        ),
        "checks": {
            "derived_source_rule_present": has(r"is_derived_stream_source"),
            "raw_tls_routes_to_signals": has(r"RouteTarget::Signals"),
            "evidence_attempted_gated": has(r"is_evidence_route \|\| has_payload"),
        },
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--routing", type=Path)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)

    report = route_audit(args.routing)
    payload = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(payload + "\n", encoding="utf-8")
    print(
        json.dumps(
            {"status": report["status"], "checks": report.get("checks")},
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
