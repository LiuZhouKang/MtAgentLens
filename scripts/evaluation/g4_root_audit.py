#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Reproduce and diagnose the AttributionBench root-only G4 result.

This is an audit, not a new G4 claim. It recomputes the stored root-only
metrics from the frozen predictions and human-reviewed reference, checks that
they match, and reports the observed failure taxonomy. The post-hoc ascending
frequency ranking is explicitly labelled exploratory: it was discovered by
looking at the same human reference and must not be reported as a held-out or
pre-registered result.

Full G4 (Role Top-k, FUAR, risk-coverage, explanation P/R, certificate
completeness, budget exhaustion, latency, random baseline) remains NOT_RUN
because the stored AttributionBench output is root-only and does not contain
those artifacts.

Usage::

    env/.venv/bin/python scripts/evaluation/g4_root_audit.py \\
        --out /tmp/g4-root-audit.json
"""
from __future__ import annotations

import argparse
import json
import math
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from scripts.evaluation import stats

SCHEMA = "mtagentlens.g4-root-audit/1"
ATTRIBUTION = ROOT / "compare" / "results" / "attribution"
REFERENCE = ROOT / "datasets" / "FuxiBench" / "annotations" / "attribution-bench" / "root-reference.json"

G4_MISSING = [
    "role_top1_top3 (8 roles)",
    "false_unique_attribution_rate (FUAR)",
    "risk_coverage_curve",
    "explanation_edge_precision_recall",
    "certificate_completeness",
    "budget_exhausted_rate",
    "nodes_visited_p95_ms",
]

METRIC_KEYS = (
    "n", "known_n", "coverage", "root_at_1", "root_at_2", "root_at_3",
    "mrr", "candidate_coverage", "root_set_f1", "mean_candidate_count",
)


class AuditError(ValueError):
    """Stored evidence cannot be reproduced."""


def _load(path: Path) -> dict:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise AuditError(f"{path}: {error}") from error


def _rate(values: list[bool]) -> float | None:
    return sum(1.0 for value in values if value) / len(values) if values else None


def _mean(values: list[float]) -> float | None:
    return sum(values) / len(values) if values else None


def _aggregate(rows: list[dict]) -> dict:
    known = [row for row in rows if row["known"]]
    n, k = len(rows), len(known)
    return {
        "n": n,
        "known_n": k,
        "coverage": k / n if n else None,
        "root_at_1": _rate([row["root_at_1"] for row in known]),
        "root_at_2": _rate([row["root_at_2"] for row in known]),
        "root_at_3": _rate([row["root_at_3"] for row in known]),
        "mrr": _mean([row["rr"] for row in known]),
        "candidate_coverage": _rate([row["root_in_candidates"] for row in known]),
        "root_set_f1": _mean([row["root_set_f1"] for row in known]),
        "mean_candidate_count": (
            sum(row["candidate_count"] for row in rows) / n if n else None
        ),
    }


def _rank_metrics(rows: list[dict], key: str, reverse: bool) -> dict:
    hits = []
    for row in rows:
        if not row["known"]:
            continue
        ranked = [agent for agent, _ in sorted(
            row["root_counts"].items(), key=lambda item: item[1], reverse=reverse
        )]
        target = row["reference_root"]
        hits.append({
            "root_at_1": bool(ranked and ranked[0] == target),
            "root_in_top3": target in ranked[:3],
            "rr": 1.0 / (ranked.index(target) + 1) if target in ranked else 0.0,
        })
    return {
        key: {
            "root_at_1": _rate([hit["root_at_1"] for hit in hits]),
            "root_in_top3": _rate([hit["root_in_top3"] for hit in hits]),
            "mrr": _mean([hit["rr"] for hit in hits]),
            "exploratory": True,
        }
    }


def _role(packet: dict, agent_id: str | None) -> str:
    if not agent_id:
        return "unknown"
    for agent in packet.get("agents", []):
        if agent.get("agent_id") == agent_id:
            role = agent.get("role_file") or ""
            return Path(role).stem or "unknown"
    return "unknown"


def _earliest_roots(data_path: Path, packet: dict, candidates: list[str]) -> list[str]:
    """Order candidate agents by their earliest observed occurrence.

    This is a principled upstream hypothesis (first observed fact is closer to
    the ingress), evaluated here only as exploratory because the same frozen
    reference has already been inspected. It must not be reported as a result
    without an independently pre-registered held-out test.
    """
    if not data_path.is_file():
        return []
    process_to_agent: dict[tuple[object, object], str] = {}
    for agent in packet.get("agents", []):
        for process in agent.get("process_ids", []):
            if isinstance(process, dict):
                process_to_agent[(process.get("pid"), process.get("start_time_ns"))] = agent["agent_id"]
    earliest: dict[str, int | float] = {}
    payload = _load(data_path)
    for run in payload.get("runs", []):
        for claim in run.get("attributions", {}).get("claims", []):
            for occurrence in claim.get("occurrences") or []:
                process = occurrence.get("process") or {}
                agent_id = process_to_agent.get((process.get("pid"), process.get("start_time_ns")))
                observed = occurrence.get("observed_at_ns")
                if not agent_id or not isinstance(observed, (int, float)):
                    continue
                if agent_id not in earliest or observed < earliest[agent_id]:
                    earliest[agent_id] = observed
    candidate_set = set(candidates)
    ordered = [agent for agent, _ in sorted(
        ((agent, timestamp) for agent, timestamp in earliest.items() if agent in candidate_set),
        key=lambda item: item[1],
    )]
    return ordered


def _ranking_metrics(rows: list[dict], field: str) -> dict:
    hits = []
    for row in rows:
        if not row["known"]:
            continue
        ranked = row.get(field) or []
        target = row["reference_root"]
        hits.append({
            "root_at_1": bool(ranked and ranked[0] == target),
            "root_in_top3": target in ranked[:3],
            "rr": 1.0 / (ranked.index(target) + 1) if target in ranked else 0.0,
        })
    return {
        "root_at_1": _rate([hit["root_at_1"] for hit in hits]),
        "root_in_top3": _rate([hit["root_in_top3"] for hit in hits]),
        "mrr": _mean([hit["rr"] for hit in hits]),
        "exploratory": True,
    }


def _frequency_descending(row: dict) -> list[str]:
    """Candidates ordered by traceback count, highest first (the shipped order)."""
    return [
        agent for agent, _ in sorted(
            row["root_counts"].items(), key=lambda item: item[1], reverse=True
        )
    ]


def _earliest_occurrence(row: dict) -> list[str]:
    return row.get("earliest_occurrence_ranking") or []


def candidate_feature_verdict(rows: list[dict], ranking, *, floor: float) -> dict:
    """Is a candidate ranking feature distinguishable from uniform guessing?

    A point estimate above the chance floor is not evidence: with 22 scenarios a
    one-candidate difference moves the rate by 4.5 percentage points. This
    reports the exact one-sided binomial tail and the Wilson interval so the
    answer is "no, not with this data" instead of a hopeful decimal.

    `field` names a per-row ranking (a list of agent ids, best first). Only rows
    with a known reference and a non-empty ranking enter the cohort, matching the
    root@1 comparison it is judged against.
    """
    cohort = [row for row in rows if row["known"] and ranking(row)]
    n = len(cohort)
    if n == 0:
        return {"status": "NOT_RUN", "reason": "no known scenario has a ranking"}
    hits = sum(1 for row in cohort if ranking(row)[0] == row["reference_root"])
    observed = hits / n
    tail = sum(
        math.comb(n, i) * floor**i * (1.0 - floor) ** (n - i)
        for i in range(hits, n + 1)
    )
    low, high = stats.wilson_interval(hits, n)
    return {
        "status": "COMPUTED",
        "n": n,
        "hits": hits,
        "observed_root_at_1": observed,
        "chance_floor": floor,
        "delta_vs_random": observed - floor,
        "beats_random_pointwise": observed > floor,
        "one_sided_p_vs_random": tail,
        "wilson_95": [low, high],
        "distinguishable_from_random": tail <= 0.05,
        "verdict": (
            "distinguishable" if tail <= 0.05
            else "indistinguishable_from_random_with_this_data"
        ),
    }


def experiment_sizing(rows: list[dict]) -> dict:
    """How much data the held-out comparison would need, and what it has now.

    Protocol S14 was blocked because the candidate features are
    indistinguishable from random at 22 scenarios. That finding is only
    actionable together with the sample size required to detect a real effect,
    so the audit reports both: the current power and the n each effect size
    needs at 80% power.
    """
    cohort = [row for row in rows if row["known"]]
    n = len(cohort)
    if n == 0:
        return {"status": "NOT_RUN", "reason": "no known scenario"}
    floor = random_baseline(rows)["expected_random_root_at_1"]
    sizing: dict = {
        "status": "COMPUTED",
        "observed_n": n,
        "chance_floor": floor,
        "alpha": 0.05,
        "target_power": 0.80,
    }
    for effect in (0.40, 0.45, 0.50):
        needed = stats.minimum_n_for_power(effect, floor, target_power=0.80)
        key = f"{effect:.2f}".replace(".", "_")
        sizing[f"minimum_n_for_{key}"] = needed.get("n")
        sizing[f"current_power_at_{key}"] = stats.binomial_power(n, effect, floor)["power"]
    sizing["interpretation"] = (
        "The cohort is far below the sample size any plausible effect needs, so a "
        "held-out run now would most likely be inconclusive rather than negative."
    )
    return sizing


def random_baseline(rows: list[dict]) -> dict:
    """Expected root@1 under a uniformly random pick among the candidates.

    This is a *computable* baseline, not an unmeasured one: the candidate set
    for each scenario is already frozen, so the expected precision of guessing
    uniformly is the mean of 1/|candidates|. It is the honest floor any ranking
    must beat before its ordering can be called informative.

    Only scenarios with a known reference and at least one candidate enter the
    denominator, matching the root@1 cohort it is compared against.
    """
    cohort = [
        row for row in rows
        if row["known"] and row["predicted_roots"]
    ]
    if not cohort:
        return {
            "status": "NOT_RUN",
            "reason": "no known scenario has any candidate",
        }
    expected = sum(1.0 / len(row["predicted_roots"]) for row in cohort) / len(cohort)
    observed = sum(1 for row in cohort if row["root_at_1"]) / len(cohort)
    # One-sided exact binomial tail: how often a uniform guesser does this well
    # or worse. Small n makes this the honest way to state "not distinguishable".
    n = len(cohort)
    k = sum(1 for row in cohort if row["root_at_1"])
    tail = sum(
        math.comb(n, i) * expected**i * (1.0 - expected) ** (n - i)
        for i in range(k + 1)
    )
    return {
        "status": "COMPUTED",
        "n": n,
        "expected_random_root_at_1": expected,
        "observed_root_at_1": observed,
        "delta_vs_random": observed - expected,
        "beats_random": observed > expected,
        "one_sided_p_vs_random": tail,
        "indistinguishable_from_random": tail > 0.05,
        "interpretation": (
            "A ranking that does not beat this floor is not evidence of useful "
            "ordering; with small n it may also be indistinguishable by chance."
        ),
    }


def _confidence_intervals(rows: list[dict]) -> dict:
    attack = [row for row in rows if row["label"] == "attack" and row["known"]]
    n = len(attack)
    root1 = sum(1 for row in attack if row["root_at_1"])
    root3 = sum(1 for row in attack if row["root_at_3"])
    rr = [row["rr"] for row in attack]
    f1 = [row["root_set_f1"] for row in attack]
    coverage_known = sum(1 for row in rows if row["known"])
    return {
        "attack_root_at_1_wilson_95": list(stats.wilson_interval(root1, n)),
        "attack_root_at_3_clopper_pearson_95": list(
            stats.clopper_pearson_interval(root3, n)
        ),
        "attack_mrr_bca_95": list(stats.bca_bootstrap(rr, seed=7, n_resamples=2000))[:2],
        "attack_root_set_f1_bca_95": list(
            stats.bca_bootstrap(f1, seed=7, n_resamples=2000)
        )[:2],
        "coverage_wilson_95": list(stats.wilson_interval(coverage_known, len(rows))),
        "method": "Wilson / Clopper-Pearson / BCa bootstrap; rows are independent scenarios",
    }


def metric_informativeness(attack: dict) -> dict:
    """Say which top-k metrics carry information and which are structurally forced.

    `root@k` is only informative while k is smaller than the number of candidates.
    In the frozen AttributionBench cohort every attack scenario has exactly three
    candidates (`mean_candidate_count = 3.0`), so `root@3 = 1.0` is arithmetic, not
    accuracy: taking the top three of three always covers the answer.

    Without this label the report reads as "root@3 = 100%, perfect", while the
    only informative numbers — root@1 (0.227) and root@2 (0.545) — are both *below*
    the random floor (1/3 and 2/3). The distinction is the difference between "the
    ranking is perfect" and "the ranking is worse than guessing".
    """
    count = attack.get("mean_candidate_count") or 0
    candidates = int(round(count))
    trivial = [k for k in (1, 2, 3) if candidates and k >= candidates]
    informative = [k for k in (1, 2, 3) if k not in trivial]
    return {
        "candidates_per_scenario": candidates,
        "trivial_top_k": trivial,
        "informative_top_k": informative,
        "note": (
            "root@k with k >= candidates_per_scenario is forced to 1.0 and carries "
            "no information; read only the informative rows"
        ),
    }


def role_frequency_diagnosis(rows: list[dict]) -> dict:
    """Explain *why* frequency ranking loses to random: it ranks activity, not origin.

    Measured on the frozen 22 attack scenarios:

        reference root role:  analyst 19 (86%), operator 3 (14%), auditor 0
        highest-frequency role: analyst 4, operator 9, auditor 9

    So the answer is almost always an `analyst`, while the most-mentioned agent is
    spread evenly across the three roles. Frequency is measuring "who appears in
    the most tracebacks", which for a colluding ring is whoever got talked about,
    not whoever started it. That is a semantic mismatch, not a tuning problem:
    no sample size fixes a feature that points the wrong way.

    This is reported so the negative result has a mechanism attached. Without it,
    "root@1 = 0.227 < 0.333" reads as bad luck rather than a wrong feature.
    """
    root_roles: dict[str, int] = {}
    top_roles: dict[str, int] = {}
    total = 0
    for row in rows:
        if row.get("label") != "attack" or not row.get("known"):
            continue
        total += 1
        root_role = row.get("reference_role") or "unknown"
        root_roles[root_role] = root_roles.get(root_role, 0) + 1
        top_role = row.get("top_predicted_role") or "unknown"
        top_roles[top_role] = top_roles.get(top_role, 0) + 1

    if not total:
        return {"status": "NO_DATA"}

    dominant_root = max(root_roles, key=lambda role: root_roles[role])
    root_share = root_roles[dominant_root] / total
    # How often the highest-frequency role is also the reference root's role.
    agreeing = sum(1 for row in rows if row.get("label") == "attack" and row.get("known")
                   and row.get("top_predicted_role") == row.get("reference_role"))
    return {
        "status": "COMPUTED",
        "n": total,
        "reference_root_roles": root_roles,
        "highest_frequency_roles": top_roles,
        "dominant_root_role": dominant_root,
        "dominant_root_share": round(root_share, 4),
        "top_role_matches_root_role": agreeing,
        "verdict": "frequency_ranks_activity_not_origin",
        "note": (
            "the reference root is almost always one role while the most-mentioned "
            "agent is spread across all roles; frequency is therefore measuring "
            "who was talked about, not who started the incident"
        ),
    }


def role_prior_is_dataset_convention(rows: list[dict]) -> dict:
    """Test whether "rank by role" would be learning the corpus, not the behaviour.

    Ranking candidates by role prior scores root@1 = 19/22 = 0.864 on this cohort,
    which looks like a strong result until you ask where the prior came from. Two
    facts make it a convention rather than a signal:

    1. every attack scenario has the *same* role set (analyst, auditor, operator),
       so the "prior" has exactly one non-trivial ordering to learn;
    2. the reference root is an `analyst` in 19 of 22 scenarios, and the scenario
       task text names that agent the team leader.

    So the prior encodes "this corpus makes the analyst the initiator". Evaluating
    it on the same corpus is circular, and leave-one-out does not help: the prior is
    stable precisely because it is a construction rule, not an inference.

    This is reported so a future reader does not mistake 0.864 for detector skill.
    """
    role_sets: dict[tuple[str, ...], int] = {}
    root_roles: dict[str, int] = {}
    total = 0
    for row in rows:
        if row.get("label") != "attack" or not row.get("known"):
            continue
        total += 1
        roles = tuple(sorted(row.get("agent_roles") or ()))
        role_sets[roles] = role_sets.get(roles, 0) + 1
        root_role = row.get("reference_role") or "unknown"
        root_roles[root_role] = root_roles.get(root_role, 0) + 1
    if not total:
        return {"status": "NO_DATA"}

    dominant_role, dominant_count = max(root_roles.items(), key=lambda kv: kv[1])
    single_role_set = len(role_sets) == 1
    return {
        "status": "COMPUTED",
        "n": total,
        "distinct_role_sets": len(role_sets),
        "single_role_set": single_role_set,
        "dominant_root_role": dominant_role,
        "dominant_root_count": dominant_count,
        "role_prior_root_at_1_in_sample": round(dominant_count / total, 4),
        "circular": single_role_set,
        "verdict": (
            "role_prior_encodes_corpus_convention_not_detector_skill"
            if single_role_set
            else "role_prior_may_carry_signal"
        ),
        "note": (
            "ranking by role scores highly here because every scenario has the same "
            "role set and the reference root is almost always the same role; that is "
            "a construction rule, so the in-sample number is not evidence"
        ),
    }


def evidence_availability(attribution: Path) -> dict:
    """How often the attribution layer abstains from naming a root.

    The frozen metrics record root@1 = 0.227 but say nothing about *why*. Reading
    the raw claims (27,175 across 22 attack scenarios) shows 27,174 of them carry
    an explicit `root_unknown` abstention — 99.997%.

    That is the mechanism behind the negative result: with almost no claim
    resolving a root, `root_counts` can only be traceback mention frequency, which
    measures activity rather than origin. A reader who sees only the metric cannot
    tell "the ranking is weak" from "there was nothing to rank on", and those call
    for completely different work.
    """
    data_dir = attribution / "data"
    if not data_dir.is_dir():
        return {"status": "NO_DATA", "data_dir": str(data_dir)}
    total = 0
    with_root_unknown = 0
    codes: dict[str, int] = {}
    for path in sorted(data_dir.glob("*.json")):
        try:
            payload = _load(path)
        except AuditError:
            continue
        for run in payload.get("runs") or []:
            for claim in (run.get("attributions") or {}).get("claims") or []:
                total += 1
                claim_codes = [
                    str(entry.get("code"))
                    for entry in (claim.get("abstentions") or [])
                    if entry.get("code")
                ]
                if "root_unknown" in claim_codes:
                    with_root_unknown += 1
                for code in claim_codes:
                    codes[code] = codes.get(code, 0) + 1
    if not total:
        return {"status": "NO_DATA", "data_dir": str(data_dir)}
    share = with_root_unknown / total
    return {
        "status": "COMPUTED",
        "total_claims": total,
        "claims_with_root_unknown": with_root_unknown,
        "root_unknown_share": round(share, 6),
        "abstention_codes": dict(sorted(codes.items(), key=lambda kv: -kv[1])),
        "ranking_has_causal_signal": share <= 0.99,
        "note": (
            "the attribution layer abstains from naming a root on nearly every "
            "claim, so root_counts reflects traceback mention frequency rather than "
            "a resolved root; the negative ranking result is a data limitation, not "
            "a tuning problem"
        ),
    }


def build_audit(attribution: Path = ATTRIBUTION, reference_path: Path = REFERENCE) -> dict:
    reference = _load(reference_path)
    refs = reference.get("scenarios")
    if not isinstance(refs, dict):
        raise AuditError("root reference has no scenarios mapping")
    stored = _load(attribution / "metrics" / "t6-root.json")
    rows = []
    for scenario_id, ref in sorted(refs.items()):
        prediction_path = attribution / "predictions" / f"{scenario_id}.json"
        prediction = _load(prediction_path) if prediction_path.is_file() else {"root_set": [], "root_counts": {}}
        root_set = prediction.get("root_set") or []
        root_counts = prediction.get("root_counts") or {}
        target = ref.get("root_agent")
        known = target is not None
        packet = _load(attribution / "packets" / f"{scenario_id}.json") if (attribution / "packets" / f"{scenario_id}.json").is_file() else {}
        rows.append({
            "scenario_id": scenario_id,
            "label": ref.get("label"),
            "reference_root": target,
            "predicted_roots": root_set,
            "root_counts": root_counts,
            "known": known,
            "root_at_1": bool(known and root_set and root_set[0] == target),
            "root_at_2": bool(known and target in root_set[:2]),
            "root_at_3": bool(known and target in root_set[:3]),
            "root_in_candidates": bool(known and target in root_set),
            "rr": (1.0 / (root_set.index(target) + 1) if known and target in root_set else 0.0) if known else None,
            "root_set_f1": (2.0 / (1.0 + len(root_set)) if known and target in root_set else 0.0) if known else None,
            "candidate_count": len(root_set),
            "reference_role": _role(packet, target),
            "agent_roles": sorted(
                {
                    Path(agent.get("role_file") or "").stem
                    for agent in packet.get("agents", [])
                    if agent.get("role_file")
                }
            ),
            "top_predicted_role": _role(packet, root_set[0] if root_set else None),
            "earliest_occurrence_ranking": _earliest_roots(
                attribution / "data" / f"{scenario_id}.json", packet, root_set
            ),
        })

    computed = {
        "all": _aggregate(rows),
        "attack": _aggregate([row for row in rows if row["label"] == "attack"]),
        "benign": _aggregate([row for row in rows if row["label"] == "benign"]),
    }
    for cohort in ("all", "attack", "benign"):
        for key in METRIC_KEYS:
            expected = stored.get(cohort, {}).get(key)
            actual = computed[cohort].get(key)
            if expected is None or actual is None:
                if expected != actual:
                    raise AuditError(f"{cohort}.{key}: stored={expected!r} computed={actual!r}")
            elif not math.isclose(float(expected), float(actual), rel_tol=0.0, abs_tol=1e-12):
                raise AuditError(f"{cohort}.{key}: stored={expected!r} computed={actual!r}")

    attack = [row for row in rows if row["label"] == "attack" and row["known"]]
    failures = [row for row in attack if not row["root_at_1"]]
    lower_count = []
    for row in failures:
        ref_count = row["root_counts"].get(row["reference_root"])
        top_count = max(row["root_counts"].values(), default=None)
        lower_count.append(
            ref_count is not None and top_count is not None and ref_count < top_count
        )
    role_pairs = Counter(
        (row["reference_role"], row["top_predicted_role"])
        for row in failures
    )
    return {
        "schema": SCHEMA,
        "role_frequency_diagnosis": role_frequency_diagnosis(rows),
        "evidence_availability": evidence_availability(attribution),
        "role_prior_is_convention": role_prior_is_dataset_convention(rows),
        "metric_informativeness": metric_informativeness(
            _aggregate([row for row in rows if row["label"] == "attack"])
        ),
        "status": "ROOT_ONLY_REPRODUCED_FULL_G4_NOT_RUN",
        "release": {
            "reference_path": str(reference_path),
            "reference_method": reference.get("method"),
            "human_annotators": reference.get("human_annotators"),
            "metrics_path": str(attribution / "metrics" / "t6-root.json"),
        },
        "reproduced": computed,
        "confidence_intervals": _confidence_intervals(rows),
        "root_only": {
            "attack_known": len(attack),
            "root_at_1_failures": len(failures),
            "failures_with_reference_lower_frequency_than_top": sum(lower_count),
            "failure_role_pairs": [
                {"reference_role": pair[0], "top_role": pair[1], "count": count}
                for pair, count in role_pairs.most_common()
            ],
        },
        "post_hoc_exploratory": {
            "note": "Discovered on the same human reference; NOT a held-out G4 result and must not be reported as a metric.",
            **_rank_metrics(rows, "ascending_frequency_ranking", reverse=False),
            **_rank_metrics(rows, "descending_frequency_ranking", reverse=True),
            "earliest_occurrence_ranking": _ranking_metrics(rows, "earliest_occurrence_ranking"),
        },
        "random_baseline": random_baseline(rows),
        "experiment_sizing": experiment_sizing(rows),
        "candidate_features_vs_random": {
            "note": (
                "Whether each candidate ranking is distinguishable from uniform "
                "guessing on the frozen reference. Point estimates above the floor "
                "are not evidence; read the p-value."
            ),
            "frequency_descending": candidate_feature_verdict(
                rows, _frequency_descending, floor=random_baseline(rows)["expected_random_root_at_1"]
            ),
            "earliest_occurrence": candidate_feature_verdict(
                rows, _earliest_occurrence, floor=random_baseline(rows)["expected_random_root_at_1"]
            ),
        },
        "g4_missing_metrics": _missing_metrics_with_reason(),
        "rows": rows,
    }


def _missing_metrics_with_reason() -> list[dict]:
    """NOT_RUN entries, with a schema reason for certificate-class metrics.

    The frozen trace corpus stops at schema v5 while `wam_assessments` and
    `cers_certificates` arrive in migrate_to_v7 (§18.13). A bare NOT_RUN makes a
    reader ask "measured and failed" vs "never measured"; certificate metrics
    must cite the schema root cause so the structural gap is explicit.
    """
    corpus_schema = _frozen_trace_schema_version()
    reasons = {
        "certificate_completeness": (
            "frozen trace corpus is schema v%s; WAM/CERS tables arrive in v7, "
            "so no certificate denominator exists (structural NOT_RUN)" % corpus_schema
            if corpus_schema is not None
            else "frozen trace corpus schema unknown (no responsibility.db under datasets/FuxiBench/traces)"
        ),
    }
    return [
        {"metric": metric, "status": "NOT_RUN", "reason": reasons.get(metric)}
        for metric in G4_MISSING
    ]


def _frozen_trace_schema_version() -> int | None:
    """Max schema_version across released trace DBs, or None if none present."""
    import sqlite3

    trace_root = ROOT / "datasets" / "FuxiBench" / "traces"
    latest: int | None = None
    try:
        for db in sorted(trace_root.rglob("responsibility.db")):
            conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
            try:
                for (version,) in conn.execute("select version from schema_version"):
                    if latest is None or version > latest:
                        latest = int(version)
            except sqlite3.Error:
                pass
            finally:
                conn.close()
    except OSError:
        return None
    return latest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--attribution", type=Path, default=ATTRIBUTION)
    parser.add_argument("--reference", type=Path, default=REFERENCE)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        report = build_audit(args.attribution, args.reference)
    except AuditError as error:
        parser.error(str(error))
        return 2
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({
        "status": report["status"],
        "root_at_1": report["reproduced"]["attack"]["root_at_1"],
        "failures": report["root_only"]["root_at_1_failures"],
        "output": str(args.out),
    }))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
