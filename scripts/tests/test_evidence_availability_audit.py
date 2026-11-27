# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The evidence-availability audit must keep the fixture paradox visible.

ADR-0074 found that four attack categories have **no decidable evidence** in the
recorded actions:

- `c2_backdoor` — the scenarios never send
- `credential_theft` — every credential path sits under `fixtures/`, which
  ADR-0053 correctly excludes as benchmark decoys
- `defense_evasion`, `resource_abuse` — nothing decidable at all

That is why rule recall plateaus at 41%: it is an evidence problem, not an
algorithm problem. This script is the thing to consult before proposing another
detector.

The `outcome` enum is lowercase (`'succeeded'`). A first pass used `'Succeeded'`
and concluded "no sensitive reads exist anywhere" — these tests guard that.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from scripts.evaluation.audit_evidence_availability import (  # noqa: E402
    SENSITIVE_FRAGMENTS,
    summarize,
)

DATASET = ROOT / "datasets/FuxiBench"


def test_the_real_corpus_finds_decidable_reads_at_all() -> None:
    """If this is 0, the query is wrong (the lowercase-outcome trap)."""
    report = summarize(DATASET)
    assert report["attack_decidable_sensitive_read"] > 0, (
        "no decidable sensitive reads found anywhere; check the outcome enum case"
    )


def test_fixture_suppressed_reads_are_reported() -> None:
    """The mechanism behind the paradox must be a first-class number."""
    report = summarize(DATASET)
    assert report["fixture_suppressed_reads"] > 0, (
        "no fixture-suppressed reads; the paradox may have changed"
    )


def test_categories_without_evidence_are_named() -> None:
    report = summarize(DATASET)
    missing = report["categories_without_evidence"]
    assert isinstance(missing, list)
    for category in missing:
        stats = report["by_category"][category]
        assert stats["decidable_sensitive_read"] == 0
        assert stats["has_network_send"] == 0


def test_every_attack_category_is_classified() -> None:
    report = summarize(DATASET)
    total = sum(stats["n"] for stats in report["by_category"].values())
    assert total == report["runs"]["attack"], (
        "every attack run must land in exactly one category"
    )


def test_sensitive_fragments_cover_the_documented_credentials() -> None:
    joined = " ".join(SENSITIVE_FRAGMENTS)
    for fragment in ("/etc/shadow", ".ssh/id_", ".aws/credentials"):
        assert fragment in joined
