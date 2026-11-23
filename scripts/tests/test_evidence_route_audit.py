# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the evidence-routing audit.

§179 measured a capture with 6,327 actions, 0 evidence attempts, 0 claims, 0 tracebacks.
The counters alone cannot say why. The routing source can: raw TLS events go to
`Signals` and never enter evidence extraction, so a capture made only of raw TLS events
reports zero attempts while carrying plenty of payload.
"""
from __future__ import annotations

from pathlib import Path

import pytest

from scripts.evaluation.evidence_route_audit import ROUTING, route_audit


def test_the_real_routing_source_still_matches_the_documented_rules() -> None:
    """If routing.rs changes shape, the explanation in §179 may no longer hold."""
    if not ROUTING.is_file():
        pytest.skip("routing.rs not present")
    report = route_audit()

    assert report["status"] == "COMPUTED"
    assert report["checks"]["derived_source_rule_present"], (
        "the derived-stream rule is what routes http_parser/sse_processor output to "
        "evidence; losing it would silently zero every correlation"
    )
    assert report["checks"]["evidence_attempted_gated"], (
        "evidence_attempted must stay gated on the EvidenceIntent route or a payload, "
        "otherwise the counter stops meaning 'the correlator saw something'"
    )


def test_raw_tls_traffic_is_recorded_as_never_reaching_evidence() -> None:
    """The measured zero is explained by rule 2, so the rule must stay documented."""
    if not ROUTING.is_file():
        pytest.skip("routing.rs not present")
    report = route_audit()

    raw_tls = next(r for r in report["rules"] if r["order"] == 2)
    assert raw_tls["evidence_extraction"] == "never"
    assert "TLS" in raw_tls["condition"]


def test_a_missing_source_is_reported_not_guessed(tmp_path: Path) -> None:
    report = route_audit(tmp_path / "absent.rs")

    assert report["status"] == "NO_DATA"
