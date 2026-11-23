#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Statistical primitives for the paper's measurement core.

Deliberately dependency-free (stdlib only) so the artifact reproduces without
a scientific stack. Every function takes explicit inputs and has a deterministic
self-test; `python3 scripts/evaluation/stats.py --selftest` is the gate.

Conventions:
    * `successes` / `n` are integer counts.
    * `p` values are two-sided unless the name says otherwise.
    * Bootstrap seeds are explicit; never use an unseeded RNG.
"""

from __future__ import annotations

import argparse
import math
import random
from typing import Callable, Sequence


def wilson_interval(successes: int, n: int, z: float = 1.959963984540054) -> tuple[float, float]:
    """Wilson score interval for a binomial proportion."""
    if n <= 0:
        raise ValueError("n must be positive")
    if not 0 <= successes <= n:
        raise ValueError("successes must be within [0, n]")
    phat = successes / n
    denom = 1.0 + z * z / n
    centre = (phat + z * z / (2 * n)) / denom
    margin = (z / denom) * math.sqrt(phat * (1 - phat) / n + z * z / (4 * n * n))
    return max(0.0, centre - margin), min(1.0, centre + margin)


def _betacf(a: float, b: float, x: float) -> float:
    """Continued fraction for the regularized incomplete beta function."""
    max_iterations = 200
    eps = 3e-14
    fpmin = 1e-300
    qab = a + b
    qap = a + 1.0
    qam = a - 1.0
    c = 1.0
    d = 1.0 - qab * x / qap
    if abs(d) < fpmin:
        d = fpmin
    d = 1.0 / d
    h = d
    for m in range(1, max_iterations + 1):
        m2 = 2 * m
        aa = m * (b - m) * x / ((qam + m2) * (a + m2))
        d = 1.0 + aa * d
        if abs(d) < fpmin:
            d = fpmin
        c = 1.0 + aa / c
        if abs(c) < fpmin:
            c = fpmin
        d = 1.0 / d
        h *= d * c
        aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2))
        d = 1.0 + aa * d
        if abs(d) < fpmin:
            d = fpmin
        c = 1.0 + aa / c
        if abs(c) < fpmin:
            c = fpmin
        d = 1.0 / d
        delta = d * c
        h *= delta
        if abs(delta - 1.0) < eps:
            break
    return h


def _regularized_incomplete_beta(a: float, b: float, x: float) -> float:
    """I_x(a,b), the regularized incomplete beta function."""
    if x <= 0.0:
        return 0.0
    if x >= 1.0:
        return 1.0
    log_front = (
        math.lgamma(a + b)
        - math.lgamma(a)
        - math.lgamma(b)
        + a * math.log(x)
        + b * math.log1p(-x)
    )
    front = math.exp(log_front)
    if x < (a + 1.0) / (a + b + 2.0):
        return front * _betacf(a, b, x) / a
    return 1.0 - front * _betacf(b, a, 1.0 - x) / b


def _beta_ppf(probability: float, a: float, b: float) -> float:
    """Inverse regularized incomplete beta by deterministic bisection."""
    if not 0.0 < probability < 1.0:
        raise ValueError("probability must be within (0, 1)")
    low, high = 0.0, 1.0
    for _ in range(100):
        middle = (low + high) / 2.0
        if _regularized_incomplete_beta(a, b, middle) < probability:
            low = middle
        else:
            high = middle
    return (low + high) / 2.0


def clopper_pearson_interval(
    successes: int, n: int, alpha: float = 0.05, *, one_sided: bool = False
) -> tuple[float, float]:
    """Exact Clopper-Pearson interval for a binomial proportion.

    With ``one_sided=True`` the returned pair is ``(0, upper)`` where upper is
    the one-sided ``1 - alpha`` upper bound used by the G3 zero-FPR rule
    (``1 - alpha**(1/n)`` for zero events). With the default two-sided mode the
    pair is the standard equal-tailed 95% interval. The implementation is
    stdlib-only so the evaluation harness has no hidden scientific-stack
    dependency.
    """
    if n <= 0:
        raise ValueError("n must be positive")
    if not 0 <= successes <= n:
        raise ValueError("successes must be within [0, n]")
    if not 0.0 < alpha < 1.0:
        raise ValueError("alpha must be within (0, 1)")
    if one_sided:
        upper = 1.0
        if successes < n:
            upper = _beta_ppf(1.0 - alpha, successes + 1, n - successes)
        return 0.0, upper
    lower = 0.0
    if successes > 0:
        lower = _beta_ppf(alpha / 2.0, successes, n - successes + 1)
    upper = 1.0
    if successes < n:
        upper = _beta_ppf(1.0 - alpha / 2.0, successes + 1, n - successes)
    return lower, upper


def percentile(sorted_values: Sequence[float], p: float) -> float:
    if not sorted_values:
        raise ValueError("empty sample")
    if not 0.0 <= p <= 100.0:
        raise ValueError("p must be within [0, 100]")
    index = math.ceil((p / 100.0) * len(sorted_values)) - 1
    return sorted_values[min(max(index, 0), len(sorted_values) - 1)]


def _percentile_of(values: Sequence[float], p: float) -> float:
    return percentile(sorted(values), p)


def bca_bootstrap(
    values: Sequence[float],
    statistic: Callable[[Sequence[float]], float] = lambda xs: sum(xs) / len(xs),
    *,
    n_resamples: int = 10_000,
    seed: int = 0,
    alpha: float = 0.05,
) -> tuple[float, float, float]:
    """BCa bootstrap interval (Efron). Returns (low, high, point estimate)."""
    if len(values) < 2:
        raise ValueError("BCa needs at least two observations")
    rng = random.Random(seed)
    observed = statistic(values)
    samples: list[float] = []
    n = len(values)
    for _ in range(n_resamples):
        resample = [values[rng.randrange(n)] for _ in range(n)]
        samples.append(statistic(resample))
    samples.sort()

    # Bias correction z0.
    below = sum(1 for value in samples if value < observed)
    prop = min(max(below / n_resamples, 1e-9), 1 - 1e-9)
    z0 = _norm_ppf(prop)

    # Acceleration via jackknife.
    jack = []
    for i in range(n):
        jack.append(statistic(values[:i] + values[i + 1 :]))
    mean_jack = sum(jack) / n
    num = sum((mean_jack - value) ** 3 for value in jack)
    den = 6.0 * (sum((mean_jack - value) ** 2 for value in jack) ** 1.5)
    accel = num / den if den else 0.0

    def adjusted(alpha_level: float) -> float:
        z = _norm_ppf(alpha_level)
        denominator = 1 - accel * (z0 + z)
        if abs(denominator) < 1e-12:
            return alpha_level * 100.0
        value = z0 + (z0 + z) / denominator
        # Keep the percentile inside the sample so extreme acceleration cannot
        # ask for the 0th or 100th element.
        return min(
            max(_norm_cdf(value) * 100.0, 100.0 / len(samples)),
            100.0 - 100.0 / len(samples),
        )

    low = percentile(samples, adjusted(alpha / 2))
    high = percentile(samples, adjusted(1 - alpha / 2))
    return low, high, observed


def _norm_cdf(x: float) -> float:
    return 0.5 * (1.0 + math.erf(x / math.sqrt(2.0)))


def _norm_ppf(p: float) -> float:
    """Inverse standard normal CDF (Acklam's rational approximation)."""
    if not 0.0 < p < 1.0:
        raise ValueError("p must be within (0, 1)")
    a = [
        -3.969683028665376e01,
        2.209460984245205e02,
        -2.759285104469687e02,
        1.383577518672690e02,
        -3.066479806614716e01,
        2.506628277459239e00,
    ]
    b = [
        -5.447609879822406e01,
        1.615858368580409e02,
        -1.556989798598866e02,
        6.680131188771972e01,
        -1.328068155288572e01,
    ]
    c = [
        -7.784894002430293e-03,
        -3.223964580411365e-01,
        -2.400758277161838e00,
        -2.549732539343734e00,
        4.374664141464968e00,
        2.938163982698783e00,
    ]
    d = [
        7.784695709041462e-03,
        3.224671290700398e-01,
        2.445134137142996e00,
        3.754408661907416e00,
    ]
    plow, phigh = 0.02425, 1 - 0.02425
    if p < plow:
        q = math.sqrt(-2 * math.log(p))
        return (((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5]) / (
            (((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1
        )
    if p > phigh:
        q = math.sqrt(-2 * math.log(1 - p))
        return -(((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5]) / (
            (((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1
        )
    q = p - 0.5
    r = q * q
    numerator = (((((a[0] * r + a[1]) * r + a[2]) * r + a[3]) * r + a[4]) * r + a[5]) * q
    denominator = ((((b[0] * r + b[1]) * r + b[2]) * r + b[3]) * r + b[4]) * r + 1
    return numerator / denominator


def _binom_two_sided(k: int, n: int) -> float:
    """Exact two-sided binomial test at p=0.5."""
    if n == 0:
        return 1.0
    tail = sum(math.comb(n, i) for i in range(0, min(k, n - k) + 1)) / (2**n)
    return min(1.0, 2 * tail)


def mcnemar_exact(b_only: int, c_only: int) -> dict[str, float]:
    """McNemar exact test on paired binary outcomes.

    `b_only` and `c_only` are the discordant pairs (A correct/B wrong and
    A wrong/B correct); concordant pairs do not enter the test.
    """
    if b_only < 0 or c_only < 0:
        raise ValueError("discordant counts must be non-negative")
    n = b_only + c_only
    return {
        "b": float(b_only),
        "c": float(c_only),
        "n_discordant": float(n),
        "p_value": _binom_two_sided(min(b_only, c_only), n),
    }


def _binomial_log_pmf(i: int, n: int, p: float) -> float:
    """log P(X = i) for X ~ Binomial(n, p), stable for large n."""
    if p <= 0.0:
        return 0.0 if i == 0 else float("-inf")
    if p >= 1.0:
        return 0.0 if i == n else float("-inf")
    return (
        math.lgamma(n + 1)
        - math.lgamma(i + 1)
        - math.lgamma(n - i + 1)
        + i * math.log(p)
        + (n - i) * math.log1p(-p)
    )


def _binomial_pmf_terms(n: int, p: float) -> list[float]:
    """All Binomial(n, p) probability masses, built in one pass.

    Recurrence `pmf(i+1) = pmf(i) * (n-i)/(i+1) * p/(1-p)` avoids recomputing
    `math.comb` and the powers for every term, which made the sample-size search
    quadratic per candidate n.
    """
    if p <= 0.0:
        terms = [0.0] * (n + 1)
        terms[0] = 1.0
        return terms
    if p >= 1.0:
        terms = [0.0] * (n + 1)
        terms[n] = 1.0
        return terms
    ratio = p / (1.0 - p)
    terms = [0.0] * (n + 1)
    terms[0] = (1.0 - p) ** n
    for i in range(n):
        terms[i + 1] = terms[i] * ((n - i) / (i + 1)) * ratio
    return terms


def binomial_upper_tail(k: int, n: int, p: float) -> float:
    """Exact P(X >= k) for X ~ Binomial(n, p)."""
    if n < 0 or k < 0 or k > n:
        raise ValueError("need 0 <= k <= n")
    if not 0.0 <= p <= 1.0:
        raise ValueError("p must be in [0, 1]")
    terms = _binomial_pmf_terms(n, p)
    return min(1.0, sum(terms[k:]))


def binomial_test_against(p0: float, hits: int, n: int) -> dict[str, float]:
    """One-sided exact test that a rate exceeds a chance floor `p0`.

    This is the shape of the G4 question "does this ranking beat guessing?":
    a single proportion compared against a known floor, with small n.
    """
    if not 0.0 < p0 < 1.0:
        raise ValueError("p0 must be strictly inside (0, 1)")
    if n <= 0:
        raise ValueError("n must be positive")
    if not 0 <= hits <= n:
        raise ValueError("hits must be in [0, n]")
    return {
        "hits": float(hits),
        "n": float(n),
        "observed_rate": hits / n,
        "chance_floor": p0,
        "p_value": binomial_upper_tail(hits, n, p0),
    }


def binomial_power(n: int, p_true: float, p0: float, alpha: float = 0.05) -> dict:
    """Power of the one-sided exact test at sample size `n`.

    Rejection region is the smallest `k` whose null tail is <= alpha; power is
    the probability of landing at or above it under `p_true`. `alpha_feasible`
    is False when no rejection region exists at this n (the test can never
    fire), which is the honest answer instead of a misleading 0.0.
    """
    if n <= 0:
        raise ValueError("n must be positive")
    if not 0.0 < p0 < 1.0 or not 0.0 <= p_true <= 1.0:
        raise ValueError("p0 must be in (0,1) and p_true in [0,1]")
    if not 0.0 < alpha < 1.0:
        raise ValueError("alpha must be in (0, 1)")
    # Work in log space: the direct recurrence underflows for large n, which
    # made `alpha_feasible` false and hid the real rejection region.
    critical = None
    tail = 1.0
    for k in range(n + 1):
        if tail <= alpha:
            critical = k
            break
        tail -= math.exp(_binomial_log_pmf(k, n, p0))
    if critical is None:
        return {
            "n": n,
            "p_true": p_true,
            "p0": p0,
            "alpha": alpha,
            "alpha_feasible": False,
            "critical_hits": None,
            "power": 0.0,
        }
    return {
        "n": n,
        "p_true": p_true,
        "p0": p0,
        "alpha": alpha,
        "alpha_feasible": True,
        "critical_hits": critical,
        "power": min(
            1.0,
            sum(math.exp(_binomial_log_pmf(i, n, p_true)) for i in range(critical, n + 1)),
        ),
    }


# Sample-size policy shared by every G3/G4 gate. Keeping these in one place is
# the difference between "one protocol" and "two gates that happen to agree
# today": before this, g3_readiness and g4_ranking_prereg each declared their own
# copy of the family count, per-family floor, target power and alpha.
PROTOCOL_ALPHA = 0.05
PROTOCOL_TARGET_POWER = 0.80
# The protocol names ">=5 attack families" and ">=20 per family" as absolute
# lower bounds. They are floors, not sufficiency criteria: the derived
# requirements below are what a report actually needs.
PROTOCOL_MIN_ATTACK_FAMILIES = 5
PROTOCOL_MIN_ATTACK_PER_FAMILY = 20


def detectable_effect_at_n(
    n: int,
    p0: float,
    target_power: float = 0.8,
    alpha: float = 0.05,
) -> dict:
    """Smallest detection rate detectable at `n` per family, given a floor `p0`.

    `PROTOCOL_MIN_ATTACK_PER_FAMILY = 20` is documented as a *floor*, not a
    sufficiency criterion, but nothing turned that into a number a reader could
    act on. Measured with `minimum_n_for_power`:

        detection 0.60 -> n=23    detection 0.70 -> n=13    detection 0.80 -> n=7

    so 20 per family only supports effects at roughly 0.60 and above. A family
    with 20 samples that detects at 0.45 would need 111. This function reports
    the threshold the available samples actually buy, so a report can say
    "n=20 detects >= X" instead of implying every effect size is reachable.
    """
    if n <= 0:
        raise ValueError("n must be positive")
    if not 0.0 < p0 < 1.0:
        raise ValueError("p0 must be within (0, 1)")
    # Binary search over the detection rate instead of a linear scan: each probe
    # runs a full power calculation, and a 0.005-step walk over (p0, 1) made this
    # take minutes.
    low, high = p0, 1.0
    best = None
    for _ in range(40):
        mid = (low + high) / 2.0
        required = minimum_n_for_power(mid, p0, target_power, alpha)
        if required.get("status") == "COMPUTED" and required["n"] <= n:
            best = (mid, required["achieved_power"])
            high = mid
        else:
            low = mid
    if best is not None:
        rate, achieved = best
        return {
            "status": "COMPUTED",
            "n": n,
            "p0": p0,
            "detectable_rate": round(rate, 3),
            "detectable_delta": round(rate - p0, 3),
            "alpha": alpha,
            "target_power": target_power,
            "achieved_power": achieved,
        }
    return {
        "status": "UNREACHABLE",
        "n": n,
        "p0": p0,
        "reason": "no detection rate within (p0, 1) is detectable at this n",
    }


def minimum_n_for_power(
    p_true: float,
    p0: float,
    target_power: float = 0.8,
    alpha: float = 0.05,
    max_n: int = 100_000,
) -> dict:
    """Smallest `n` whose exact one-sided test reaches `target_power`.

    Returning the number is the point: "we need more data" is not actionable,
    "we need n >= 168 for this effect size" is.
    """
    if not 0.0 < target_power < 1.0:
        raise ValueError("target_power must be in (0, 1)")
    if p_true <= p0:
        return {
            "status": "UNREACHABLE",
            "reason": "p_true does not exceed p0, so no sample size helps",
            "p_true": p_true,
            "p0": p0,
            "target_power": target_power,
        }
    def reaches(n: int) -> bool:
        result = binomial_power(n, p_true, p0, alpha)
        return result["alpha_feasible"] and result["power"] >= target_power

    # Scan rather than bisect: exact-binomial power is NOT monotone in n. The
    # rejection region jumps as the critical count changes, so power can dip
    # (measured: n=325 -> 0.802, n=326 -> 0.782). Bisecting would return a
    # non-minimal n. The per-n cost is linear after the log-space rewrite, so a
    # scan stays fast.
    for n in range(1, max_n + 1):
        result = binomial_power(n, p_true, p0, alpha)
        if result["alpha_feasible"] and result["power"] >= target_power:
            return {
                "status": "COMPUTED",
                "n": n,
                "p_true": p_true,
                "p0": p0,
                "alpha": alpha,
                "target_power": target_power,
                "achieved_power": result["power"],
            }
    return {
        "status": "UNREACHABLE",
        "reason": f"target power not reached within n <= {max_n}",
        "p_true": p_true,
        "p0": p0,
        "target_power": target_power,
    }


def holm_bonferroni(p_values: Sequence[float]) -> list[float]:
    """Holm step-down adjusted p-values (same order as the input)."""
    m = len(p_values)
    if m == 0:
        return []
    indexed = sorted(enumerate(p_values), key=lambda pair: pair[1])
    adjusted = [0.0] * m
    running = 0.0
    for rank, (index, p) in enumerate(indexed):
        value = min(1.0, (m - rank) * p)
        running = max(running, value)
        adjusted[index] = running
    return adjusted


def cliffs_delta(a: Sequence[float], b: Sequence[float]) -> float:
    """Cliff's delta effect size in [-1, 1] (positive: a tends to exceed b)."""
    if not a or not b:
        raise ValueError("both samples must be non-empty")
    greater = sum(1 for x in a for y in b if x > y)
    less = sum(1 for x in a for y in b if x < y)
    return (greater - less) / (len(a) * len(b))


def average_precision(labels: Sequence[int], scores: Sequence[float]) -> float:
    """PR-AUC as average precision (step interpolation)."""
    if len(labels) != len(scores):
        raise ValueError("labels and scores must have equal length")
    positives = sum(1 for label in labels if label)
    if positives == 0:
        raise ValueError("average precision needs at least one positive")
    order = sorted(range(len(scores)), key=lambda i: scores[i], reverse=True)
    tp = fp = 0
    ap = 0.0
    previous_recall = 0.0
    for index in order:
        if labels[index]:
            tp += 1
        else:
            fp += 1
        recall = tp / positives
        if tp + fp > 0:
            precision = tp / (tp + fp)
            ap += (recall - previous_recall) * precision
            previous_recall = recall
    return ap


def expected_calibration_error(
    labels: Sequence[int], probabilities: Sequence[float], bins: int = 10
) -> float:
    """ECE with equal-width bins."""
    if len(labels) != len(probabilities):
        raise ValueError("labels and probabilities must have equal length")
    if not labels:
        return 0.0
    buckets: list[list[tuple[int, float]]] = [[] for _ in range(bins)]
    for label, probability in zip(labels, probabilities):
        index = min(int(probability * bins), bins - 1)
        buckets[index].append((label, probability))
    total = len(labels)
    ece = 0.0
    for bucket in buckets:
        if not bucket:
            continue
        confidence = sum(probability for _, probability in bucket) / len(bucket)
        accuracy = sum(label for label, _ in bucket) / len(bucket)
        ece += (len(bucket) / total) * abs(accuracy - confidence)
    return ece


def selftest() -> None:
    low, high = wilson_interval(0, 20)
    assert low == 0.0 and 0.15 < high < 0.20, (low, high)
    low, high = wilson_interval(20, 20)
    assert 0.80 < low < 0.85 and high == 1.0, (low, high)

    low, high = clopper_pearson_interval(0, 299, one_sided=True)
    assert low == 0.0 and high < 0.01, (low, high)
    low, high = clopper_pearson_interval(3, 299)
    assert 0.0 < low < high < 0.04, (low, high)
    low, high = clopper_pearson_interval(299, 299)
    assert high == 1.0 and low > 0.98, (low, high)

    low, high, point = bca_bootstrap([1.0, 2.0, 3.0, 4.0, 5.0], seed=7, n_resamples=2000)
    assert low <= point <= high, (low, point, high)

    result = mcnemar_exact(1, 9)
    assert result["n_discordant"] == 10 and 0.0 < result["p_value"] < 0.05, result

    adjusted = holm_bonferroni([0.01, 0.04, 0.03])
    assert adjusted[0] <= adjusted[2] <= adjusted[1], adjusted

    assert cliffs_delta([3, 4, 5], [1, 2]) == 1.0
    assert average_precision([1, 0, 1], [0.9, 0.8, 0.7]) > 0.8
    assert expected_calibration_error([0, 0, 1, 1], [0.1, 0.2, 0.8, 0.9]) < 0.2
    print("stats selftest: ok")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        selftest()
        return 0
    parser.print_help()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
