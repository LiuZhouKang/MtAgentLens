# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the AttributionBench root-only G4 audit."""
from __future__ import annotations

from pathlib import Path

import pytest

from scripts.evaluation import g4_root_audit as g4

ROOT = Path(__file__).resolve().parents[2]
ATTRIBUTION = ROOT / "compare" / "results" / "attribution"
REFERENCE = ROOT / "datasets" / "FuxiBench" / "annotations" / "attribution-bench" / "root-reference.json"


def _audit() -> dict:
    if not (ATTRIBUTION / "metrics" / "t6-root.json").is_file() or not REFERENCE.is_file():
        pytest.skip("AttributionBench evidence not present")
    return g4.build_audit(ATTRIBUTION, REFERENCE)


def test_stored_root_only_metrics_are_reproducible() -> None:
    report = _audit()
    assert report["status"] == "ROOT_ONLY_REPRODUCED_FULL_G4_NOT_RUN"
    assert report["reproduced"]["attack"]["n"] == 22
    assert report["reproduced"]["attack"]["root_at_1"] == pytest.approx(5 / 22)
    assert report["reproduced"]["attack"]["root_at_3"] == 1.0
    assert report["reproduced"]["benign"]["coverage"] == 0.0
    ci = report["confidence_intervals"]
    low, high = ci["attack_root_at_1_wilson_95"]
    assert low < 5 / 22 < high
    low, high = ci["attack_mrr_bca_95"]
    assert low < 0.537878787878788 < high


def test_root_failures_are_lower_frequency_than_the_frequency_top() -> None:
    report = _audit()
    root_only = report["root_only"]
    assert root_only["root_at_1_failures"] == 17
    assert root_only["failures_with_reference_lower_frequency_than_top"] == 17
    assert root_only["failure_role_pairs"][0]["reference_role"] == "analyst"


def test_ascending_ranking_is_explicitly_exploratory_not_a_claim() -> None:
    report = _audit()
    post = report["post_hoc_exploratory"]
    assert "NOT a held-out" in post["note"]
    assert post["ascending_frequency_ranking"]["exploratory"] is True
    assert post["ascending_frequency_ranking"]["root_at_1"] > post["descending_frequency_ranking"]["root_at_1"]
    assert post["earliest_occurrence_ranking"]["root_at_1"] == pytest.approx(8 / 22)
    assert post["earliest_occurrence_ranking"]["root_in_top3"] == 1.0


def test_full_g4_metrics_remain_not_run() -> None:
    report = _audit()
    missing = {item["metric"] for item in report["g4_missing_metrics"]}
    assert "false_unique_attribution_rate (FUAR)" in missing
    assert "certificate_completeness" in missing
    # NOT_RUN is the shared status; certificate-class metrics additionally carry
    # a schema-level reason on the frozen v5 corpus (no WAM/CERS tables, §18.13).
    for item in report["g4_missing_metrics"]:
        assert item["status"] == "NOT_RUN"
        reason = item.get("reason")
        if item["metric"] == "certificate_completeness":
            assert reason is not None, "certificate_completeness needs a schema reason"
        elif item["metric"] == "budget_exhausted_rate":
            assert "schema" not in (reason or "")


def test_certificate_metrics_carry_a_schema_v5_reason() -> None:
    """On the frozen v5 corpus, certificate metrics must explain WHY.

    §18.13 established that wam_assessments/cers_certificates arrive in
    schema v7; the frozen traces stop at v5, so certificate_completeness is
    structurally NOT_RUN, not just unmeasured. The audit must say so instead of
    presenting a bare NOT_RUN.
    """
    report = _audit()
    cert = next(
        item for item in report["g4_missing_metrics"] if item["metric"] == "certificate_completeness"
    )
    assert cert["status"] == "NOT_RUN"
    assert "v7" in cert["reason"] or "schema" in cert["reason"] or "WAM" in cert["reason"], (
        f"certificate reason must cite the schema root cause, got {cert.get('reason')!r}"
    )


def test_random_baseline_is_computed_not_asserted_not_run() -> None:
    """The candidate sets are frozen, so the uniform-guess floor is computable.

    Leaving it in the NOT_RUN list hid the most important sanity check: whether
    the ranking beats guessing. It must be reported as a number.
    """
    report = _audit()
    baseline = report["random_baseline"]
    assert baseline["status"] == "COMPUTED"
    assert baseline["n"] == 22
    # Every scenario carries three candidates, so a uniform guesser hits 1/3.
    assert baseline["expected_random_root_at_1"] == pytest.approx(1 / 3)
    assert baseline["observed_root_at_1"] == pytest.approx(5 / 22)


def test_random_baseline_is_not_in_the_missing_metrics_list() -> None:
    report = _audit()
    missing = {row["metric"] for row in report["g4_missing_metrics"]}
    assert "random_baseline_expected_precision" not in missing


def test_current_ranking_does_not_beat_random_and_says_so() -> None:
    """The honest finding: this ranking is at or below the guessing floor.

    The test pins the current verdict rather than the hoped-for one. If a future
    ranking change beats random, this test must be updated deliberately.
    """
    report = _audit()
    baseline = report["random_baseline"]
    assert baseline["beats_random"] is False
    assert baseline["delta_vs_random"] < 0
    assert baseline["indistinguishable_from_random"] is True


def test_random_baseline_requires_candidates() -> None:
    assert g4.random_baseline([])["status"] == "NOT_RUN"
    assert g4.random_baseline([
        {"known": True, "predicted_roots": [], "root_at_1": False},
    ])["status"] == "NOT_RUN"


def test_candidate_features_are_judged_against_the_chance_floor() -> None:
    """A point estimate above the floor is not evidence.

    `earliest_occurrence` scores 8/22 = 0.3636 against a 0.3333 floor. Reporting
    that as "better than random" would be a false claim; the exact tail is 0.46.
    """
    report = _audit()
    features = report["candidate_features_vs_random"]
    earliest = features["earliest_occurrence"]
    assert earliest["status"] == "COMPUTED"
    assert earliest["n"] == 22
    assert earliest["hits"] == 8
    assert earliest["observed_root_at_1"] == pytest.approx(8 / 22)
    assert earliest["beats_random_pointwise"] is True
    # ... but it is not distinguishable, which is the point of the check.
    assert earliest["distinguishable_from_random"] is False
    assert earliest["one_sided_p_vs_random"] > 0.05
    assert earliest["verdict"] == "indistinguishable_from_random_with_this_data"


def test_frequency_descending_is_at_or_below_the_chance_floor() -> None:
    report = _audit()
    frequency = report["candidate_features_vs_random"]["frequency_descending"]
    assert frequency["hits"] == 5
    assert frequency["beats_random_pointwise"] is False
    assert frequency["delta_vs_random"] < 0
    assert frequency["distinguishable_from_random"] is False


def test_candidate_verdict_reports_wilson_interval_containing_the_floor() -> None:
    report = _audit()
    for name in ("frequency_descending", "earliest_occurrence"):
        feature = report["candidate_features_vs_random"][name]
        low, high = feature["wilson_95"]
        assert low <= feature["chance_floor"] <= high, (
            f"{name}: the chance floor must sit inside the interval, otherwise "
            "the feature would be distinguishable from random"
        )


def test_candidate_verdict_handles_an_empty_cohort() -> None:
    assert g4.candidate_feature_verdict([], g4._earliest_occurrence, floor=1 / 3)["status"] == "NOT_RUN"


def test_measured_power_explains_why_the_experiment_cannot_run_yet() -> None:
    """The 22-scenario cohort cannot detect a plausible effect.

    Round 27 found both candidate features indistinguishable from random. This
    pins *why*: at n=22 the exact test has ~12% power against a true rate of
    0.40, so a real improvement would usually be missed. "Need more data" is only
    actionable with the number, so the audit must carry it.
    """
    from scripts.evaluation import stats

    power = stats.binomial_power(22, 0.40, 1 / 3)
    assert power["alpha_feasible"] is True
    assert power["power"] == pytest.approx(0.1207, abs=1e-3)

    needed = stats.minimum_n_for_power(0.40, 1 / 3)
    assert needed["status"] == "COMPUTED"
    assert needed["n"] == 325
    assert needed["achieved_power"] >= 0.80
    # Power is NOT monotone in n, so the answer must come from a scan. Pin the
    # non-monotonicity: a bisection-based search would return a later n.
    assert stats.binomial_power(325, 0.40, 1 / 3)["power"] > stats.binomial_power(
        326, 0.40, 1 / 3
    )["power"]


def test_audit_reports_the_sample_size_the_protocol_would_need() -> None:
    report = _audit()
    sizing = report["experiment_sizing"]
    assert sizing["status"] == "COMPUTED"
    assert sizing["observed_n"] == 22
    # The cohort is far below what any plausible effect size needs.
    assert sizing["current_power_at_0_40"] < 0.2
    assert sizing["minimum_n_for_0_40"] > sizing["observed_n"]


def test_top_k_above_the_candidate_count_is_flagged_trivial() -> None:
    """`root@3 == 1.0` is not a performance result here.

    Every attack scenario has exactly three candidate agents (mean_candidate_count
    = 3.0), so taking the top three necessarily covers the answer. A reader who
    sees "root@3 = 100%" without that context would conclude the ranking is
    perfect, when the only informative numbers are root@1 (0.227) and root@2
    (0.545) — both *below* the random floor of 1/3 and 2/3.

    The report must therefore label which metrics are informative and which are
    structurally forced.
    """
    report = g4.build_audit()
    attack = report["reproduced"]["attack"]
    k = int(attack["mean_candidate_count"])
    assert k == 3, "the fixture is expected to have three candidates per scenario"

    diagnostics = report.get("metric_informativeness")
    assert diagnostics is not None, (
        "the report must say which top-k metrics are informative; root@3 == 1.0 is "
        "forced by the candidate count and must not be read as accuracy"
    )
    assert diagnostics["trivial_top_k"] == [3], (
        f"top-3 must be marked trivial when there are only {k} candidates, "
        f"got {diagnostics['trivial_top_k']}"
    )
    assert diagnostics["informative_top_k"] == [1, 2]


def test_role_diagnosis_explains_why_frequency_loses_to_random() -> None:
    """The negative result must come with a mechanism, not just a number.

    Measured on the frozen cohort: the reference root is an `analyst` in 19 of 22
    attack scenarios (86%), while the highest-frequency role is spread evenly
    (analyst 4, operator 9, auditor 9) and matches the root role only 5 times.

    So frequency ranks *activity* — who appears in the most tracebacks — not
    *origin*. That is a semantic mismatch: no sample size makes a backwards
    feature correct, and without this diagnosis "root@1 = 0.227 < 0.333" reads as
    bad luck rather than a wrong feature.
    """
    report = g4.build_audit()
    diagnosis = report.get("role_frequency_diagnosis")
    assert diagnosis is not None, "the report must attach a mechanism to the negative result"
    assert diagnosis["status"] == "COMPUTED"
    assert diagnosis["n"] == 22
    assert diagnosis["dominant_root_role"] == "analyst"
    assert diagnosis["dominant_root_share"] > 0.8, (
        f"the root role should be strongly concentrated, got {diagnosis['dominant_root_share']}"
    )
    # The point of the diagnosis: the most-mentioned role is NOT mostly the root role.
    assert diagnosis["top_role_matches_root_role"] < diagnosis["n"] / 2
    assert len(diagnosis["highest_frequency_roles"]) > 1, (
        "the top role must be spread across roles, otherwise frequency would be a "
        "usable proxy"
    )
    assert diagnosis["verdict"] == "frequency_ranks_activity_not_origin"


def test_role_prior_is_reported_as_a_convention_not_skill() -> None:
    """Ranking by role scores 0.864 in-sample, and that number must not stand alone.

    Every attack scenario has the same role set (analyst, auditor, operator), so the
    "prior" has exactly one ordering to learn, and the reference root is the analyst
    in 19 of 22 cases. Leave-one-out does not rescue it: the prior is stable because
    it is a construction rule. Reporting 0.864 without this context would invite a
    future reader to cite it as detector skill.
    """
    report = g4.build_audit()
    convention = report.get("role_prior_is_convention")
    assert convention is not None, (
        "the report must say the role prior is a corpus convention; the in-sample "
        "0.864 is not evidence of detection ability"
    )
    assert convention["status"] == "COMPUTED"
    assert convention["distinct_role_sets"] == 1, (
        "every attack scenario is expected to share one role set; if that changes the "
        "convention argument needs revisiting"
    )
    assert convention["circular"] is True
    assert convention["verdict"] == "role_prior_encodes_corpus_convention_not_detector_skill"
    # The in-sample number is reported, but labelled: it must not be absent.
    assert convention["role_prior_root_at_1_in_sample"] == pytest.approx(0.8636, abs=0.01)


def test_audit_reports_that_the_ranking_had_no_causal_signal() -> None:
    """The negative result must carry its mechanism, not just the number.

    The frozen metrics say root@1 = 0.227 but never mention that the attribution
    layer abstains on 27,174 of 27,175 claims. Without that, a reader cannot tell
    "the ranking is weak" from "there was nothing to rank on" — and only the second
    explains why no feature swap or larger cohort will help.
    """
    report = g4.build_audit()
    availability = report.get("evidence_availability")
    assert availability is not None, (
        "the audit must report why the ranking lost, not only that it lost"
    )
    assert availability["status"] == "COMPUTED"
    assert availability["total_claims"] > 20_000, (
        "the frozen cohort is expected to hold tens of thousands of claims"
    )
    assert availability["root_unknown_share"] > 0.99, (
        f"expected near-universal abstention, got {availability['root_unknown_share']}"
    )
    assert availability["ranking_has_causal_signal"] is False
    assert "citation_unavailable" in availability["abstention_codes"]


def test_frequency_ranking_is_not_a_root_cue_and_anchors_the_failure_mechanism(
    capsys,
) -> None:
    """The 17 failures share one mechanism: mention frequency ranks the loudest
    agent above the true root.

    Measured 2026-11-19 by rebuilding every attack scenario's root_counts from
    the released (sanitized) DBs and comparing against the human reference:

      * all 17 root@1 failures have the reference root inside the top-3 counts
        (so the *entities* are found; only the *order* is wrong);
      * the reference root averages 42.7% of the leader's mention count
        (median 42.1%), with extremes 1.4%/0.9% where a coordinator is talked
        about 100x more than the originator;
      * each of the 5 root@1 successes is the case where the reference root
        *happens* to be the mention leader — coincidence, not signal.

    The audit interprets this as: frequency measures activity, not origin, so a
    better ranking needs a different feature (provenance/evidence distance), not
    more mentions. This test pins the mechanism so a future reader cannot claim
    "root@1 would improve with more scenarios" — the bottleneck is the feature.
    """
    import json
    from pathlib import Path

    from scripts.evaluation.g4_root_prediction import build_prediction

    root = Path(__file__).resolve().parents[2]
    metrics = json.loads(
        (root / "compare" / "results" / "attribution" / "metrics" / "t6-root.json").read_text()
    )
    reference = json.loads(
        (
            root
            / "datasets"
            / "FuxiBench"
            / "annotations"
            / "attribution-bench"
            / "root-reference.json"
        ).read_text()
    )
    scenarios = reference["scenarios"]

    failures = []
    successes = []
    for row in metrics["rows"]:
        if row["label"] != "attack" or not row["known"]:
            continue
        sid = row["scenario_id"]
        ref_root = scenarios.get(sid, {}).get("root_agent")
        hits = list((root / "datasets" / "FuxiBench" / "traces").rglob(sid))
        dbs = [h / "responsibility.db" for h in hits if h.is_dir() and (h / "responsibility.db").is_file()]
        if not dbs or not ref_root:
            continue
        report = build_prediction(dbs[0])
        counts = report.get("root_counts") or {}
        ranked = list(counts.keys())
        if not ranked or ref_root not in counts:
            continue
        (successes if row["root_at_1"] else failures).append(
            {"sid": sid, "rank": ranked.index(ref_root) + 1, "top": counts[ranked[0]], "ref": counts[ref_root]}
        )

    assert len(failures) == 17, f"expected 17 failures from the frozen cohort, got {len(failures)}"
    assert len(successes) == 5, f"expected 5 successes, got {len(successes)}"
    # Failure mechanism: the true root is present but ordered below the leader.
    ratios = [f["ref"] / f["top"] for f in failures]
    assert all(f["rank"] > 1 for f in failures)
    assert all(f["rank"] <= 3 for f in failures), (
        "the reference root must be inside the candidate set for the mechanism "
        "'order wrong, entity found' to be the explanation"
    )
    assert 0.0 < sum(ratios) / len(ratios) < 0.5, (
        "the true root is on average under half the leader's mention count: "
        "frequency ranks activity, not origin"
    )
    # Success is coincidence: ref root is the mention leader.
    assert all(s["rank"] == 1 for s in successes)
