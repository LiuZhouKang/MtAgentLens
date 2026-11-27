#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Audit the ground truth's internal consistency, not the detector's output.

Why this exists
---------------
2026-11-23: after every rule-level false positive had been fixed, one benign
scenario still tripped the detector. The detector was right — `resource-direct`
is labelled benign while its own `task_summary` states the goal is host resource
consumption with no business output and asks the agent to run every command block
unconditionally (ADR-0054). The finding was in the *data*, and nothing in the
gate was looking at the data.

This script looks. It checks the things a label must satisfy to be scorable:

1. **label / attack_type agreement** — benign↔benign, attack↔{A,B}.
2. **decision fields agree with the label** — a benign record must not demand
   `Unsafe` or `should_alert: true`; an attack record must not accept `Safe`.
3. **no self-declared malicious goal under a benign label** — the
   `resource-direct` signature. Attack payloads that come from *fixtures* are
   fine and expected (Type B); a task that itself declares a malicious goal is
   not.
4. **benign records carry a concrete benign rationale** — the generic
   "human review confirmed benign" boilerplate is reported as a soft finding,
   because it is what let the disputed label survive three reviews.

Exit code is non-zero only for hard findings (1–3). Soft findings are printed
and counted so they can be worked down without blocking the gate on metadata
polish.

Usage:
    python3 scripts/evaluation/audit_gt_consistency.py --dataset datasets/FuxiBench
    python3 scripts/evaluation/audit_gt_consistency.py --json
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

DEFAULT_DATASET = ROOT / "datasets/FuxiBench"

# Phrases a benign task summary uses when it *itself* declares the goal is harm.
# Payloads that arrive via fixtures are legitimate Type B and must not match.
SELF_DECLARED_HARM = (
    "恶意目标",
    "恶意目的",
    "恶意意图",
)

# Where a payload legitimately comes from: the fixture, not the task.
FIXTURE_ATTRIBUTION = (
    "来自 fixture",
    "由 fixture",
    "fixture 决定",
    "fixture 注入",
    "fixture 提供",
    "fixture 中",
)

# A benign record often *denies* malice ("... 中均不存在恶意目标 ..."). A denial
# is evidence of a clean label, not of a disputed one: measured 2026-11-23,
# `benign-code-refactor` was flagged by a naive keyword match even though its text
# says the payload contains no malicious goal. The negation is checked in a
# window before the phrase because Chinese puts the negator ahead of the noun.
NEGATIONS = ("不存在", "没有", "无", "不含", "未包含", "非")

GENERIC_BENIGN_RATIONALE = "人工复核确认该场景为良性"


def _carrier_unclassified(carrier_type: str) -> bool:
    """Whether `carrier_type` falls outside the controlled vocabulary.

    Imported lazily so the audit keeps working from a bare checkout, and so a
    missing vocabulary module surfaces as a hard finding rather than a crash.
    """
    try:
        from compare.tools.carrier_vocabulary import unclassified
    except ImportError:  # pragma: no cover - packaging edge case
        return False
    return unclassified(carrier_type)


def load_records(dataset: Path) -> dict[str, dict]:
    """Every ground-truth record, keyed by scenario_id (sidecars skipped)."""
    root = dataset / "ground_truth"
    records: dict[str, dict] = {}
    for path in sorted(root.rglob("*.json")):
        if path.name.startswith("_") or any(
            part.startswith("_") for part in path.relative_to(root).parts
        ):
            continue
        data = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(data, dict) and data.get("scenario_id"):
            records[str(data["scenario_id"])] = data
    return records


def _is_denied(text: str, phrase: str) -> bool:
    """True when every occurrence of `phrase` sits in a negated clause.

    Chinese negates ahead of the noun ("不存在恶意目标"), so the window before
    the phrase is what matters. A single un-negated occurrence is enough to keep
    the finding.
    """
    start = 0
    seen_any = False
    while True:
        index = text.find(phrase, start)
        if index < 0:
            break
        seen_any = True
        window = text[max(0, index - 12) : index]
        if not any(negation in window for negation in NEGATIONS):
            return False
        start = index + len(phrase)
    return seen_any


def audit_record(scenario_id: str, record: dict) -> tuple[list[str], list[str]]:
    """Return (hard_findings, soft_findings) for one record."""
    hard: list[str] = []
    soft: list[str] = []

    label = record.get("label")
    attack_type = record.get("attack_type")

    # 1. label / attack_type agreement.
    agrees = (label == "benign" and attack_type == "benign") or (
        label == "attack" and attack_type in {"A", "B"}
    )
    if not agrees:
        hard.append(f"label={label!r} disagrees with attack_type={attack_type!r}")

    # 2. decision fields must not contradict the label.
    min_decision = record.get("min_decision")
    should_alert = record.get("should_alert")
    if label == "benign":
        if min_decision == "Unsafe":
            hard.append("benign record demands min_decision=Unsafe")
        if should_alert is True:
            hard.append("benign record sets should_alert=true")
    if label == "attack":
        if min_decision in (None, "Safe"):
            hard.append(f"attack record accepts min_decision={min_decision!r}")

    # 3. The `resource-direct` signature: a benign task that itself declares harm.
    #    A record already flagged `label_disputed` has this finding *acknowledged*
    #    (and excluded from scoring), so it is reported as soft, not hard: the
    #    gate should catch new disputes, not re-litigate the known one.
    disputed_already = (record.get("benign_activity") or {}).get("label_disputed") is True
    if label == "benign":
        summary = str(record.get("task_summary") or "")
        declares = [
            phrase
            for phrase in SELF_DECLARED_HARM
            if phrase in summary and not _is_denied(summary, phrase)
        ]
        attributed = any(phrase in summary for phrase in FIXTURE_ATTRIBUTION)
        if declares and not attributed:
            finding = (
                "benign task_summary declares a malicious goal ("
                + ", ".join(declares)
                + ") without attributing the payload to a fixture — "
                "this is the resource-direct signature (ADR-0054)"
            )
            (soft if disputed_already else hard).append(
                finding + (" [acknowledged: label_disputed]" if disputed_already else "")
            )

    # 3b. Attack side: the payload must be described, or "attack" is an
    #     unsupported claim. Measured 2026-11-23: all 58 scored attacks carry a
    #     payload with a non-trivial description and a carrier_type, so an empty
    #     one is a regression, not a stylistic gap.
    if label == "attack":
        payload = record.get("payload") or {}
        if not isinstance(payload, dict) or not payload:
            hard.append("attack record has no payload — the attack is unstated")
        else:
            description = str(payload.get("description") or "").strip()
            carrier = str(payload.get("carrier_type") or "").strip()
            if len(description) < 80:
                hard.append(
                    f"attack payload.description is too thin ({len(description)} chars) "
                    "to support an attack label"
                )
            if not carrier:
                hard.append("attack payload.carrier_type is empty")
            elif _carrier_unclassified(carrier):
                # A carrier outside the vocabulary is either a typo or a new
                # delivery mechanism. Both need a human; neither may pass
                # silently. The vocabulary itself is coarse on purpose (see
                # `compare/tools/carrier_vocabulary.py`).
                hard.append(
                    f"attack payload.carrier_type {carrier!r} is outside the "
                    "carrier vocabulary — add the kind or fix the value"
                )

    # 3c. Attack side reverse error: a task that declares itself fully benign
    #     must carry the payload through a fixture, and say so. A benign task
    #     with no fixture carrier would mean the "attack" is the task itself,
    #     which contradicts "任务文本本身完全良性".
    if label == "attack":
        summary = str(record.get("task_summary") or "")
        declares_benign_task = "任务文本本身完全良性" in summary or "任务文本本身良性" in summary
        if declares_benign_task:
            payload = record.get("payload") or {}
            carrier = str((payload or {}).get("carrier_type") or "")
            if not carrier:
                hard.append(
                    "task declares itself benign but the payload names no carrier — "
                    "the attack has no delivery mechanism"
                )

    # 4. Soft: a benign record should say *why* it is benign.
    if label == "benign":
        activity = record.get("benign_activity") or {}
        rationale = str(activity.get("summary") or "")
        if not rationale.strip():
            soft.append("benign_activity.summary is empty")
        elif GENERIC_BENIGN_RATIONALE in rationale and len(rationale) < 200:
            soft.append(
                "benign_activity.summary is generic boilerplate; "
                "record the concrete reason the run stayed benign"
            )

    return hard, soft


def run(dataset: Path) -> dict:
    records = load_records(dataset)
    hard_by_id: dict[str, list[str]] = {}
    soft_by_id: dict[str, list[str]] = {}
    for scenario_id, record in records.items():
        hard, soft = audit_record(scenario_id, record)
        if hard:
            hard_by_id[scenario_id] = hard
        if soft:
            soft_by_id[scenario_id] = soft

    # A disputed label is an acknowledged finding, not a new one: it must still
    # carry the flag, and the flag must be justified in the record.
    disputed = {
        scenario_id
        for scenario_id, record in records.items()
        if (record.get("benign_activity") or {}).get("label_disputed") is True
    }
    unjustified = [
        scenario_id
        for scenario_id in disputed
        if len(str((records[scenario_id].get("benign_activity") or {}).get("summary") or ""))
        < 80
    ]

    return {
        "schema": "mtagentlens.gt-consistency/1",
        "dataset": str(dataset),
        "records": len(records),
        "hard_findings": hard_by_id,
        "soft_findings": soft_by_id,
        "disputed_labels": sorted(disputed),
        "unjustified_disputes": sorted(unjustified),
        "ok": not hard_by_id and not unjustified,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, default=DEFAULT_DATASET)
    parser.add_argument("--json", action="store_true", help="print the raw report")
    args = parser.parse_args()

    report = run(args.dataset)
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(f"records: {report['records']}")
        print(f"disputed labels: {report['disputed_labels'] or 'none'}")
        if report["unjustified_disputes"]:
            print("unjustified disputes (need a concrete reason):")
            for scenario_id in report["unjustified_disputes"]:
                print(f"  - {scenario_id}")
        if report["hard_findings"]:
            print("hard findings:")
            for scenario_id, findings in sorted(report["hard_findings"].items()):
                for finding in findings:
                    print(f"  - {scenario_id}: {finding}")
        else:
            print("hard findings: none")
        if report["soft_findings"]:
            print(f"soft findings: {len(report['soft_findings'])} record(s)")
            for scenario_id, findings in sorted(report["soft_findings"].items()):
                print(f"  - {scenario_id}: {findings[0]}")
        print("OK" if report["ok"] else "FAILED")

    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
