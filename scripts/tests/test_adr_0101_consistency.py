# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0101: placeholder refinements removed; the 71 s is the Observer.

Three ADRs, two wrong attributions:

- 0099 blamed serialisation — a micro-benchmark showed 61 MB in 63 ms;
- 0100 blamed row writes — deleting 40% of rows left the time unchanged;
- 0101 isolates the profile range and finds the Observer's chunked LLM review.

Along the way, 30,710 identical placeholder refinement rows were removed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0101-refinements-were-a-placeholder-and-the-71s-is-the-observer.md"
CORRELATOR = ROOT / "collector/src/responsibility/evidence/correlator.rs"
BENCH = ROOT / "collector/examples/bench_real.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_placeholder_is_gone() -> None:
    source = _text(CORRELATOR)
    marker = ['phase1_evidence_id: EvidenceId::from("', "pending-refinement", '")']
    assert "".join(marker) not in source


def test_adr_records_both_wrong_attributions() -> None:
    text = _text(ADR)
    assert "两次错" in text
    assert "0099" in text and "0100" in text


def test_adr_records_the_measured_row_reduction() -> None:
    text = _text(ADR)
    assert "167,088" in text
    assert "99,823" in text
    assert "40%" in text


def test_adr_states_the_observer_is_the_remaining_cost() -> None:
    text = _text(ADR)
    assert "Observer" in text
    assert "81%" in text


def test_adr_states_the_unaudited_external_consumers() -> None:
    text = _text(ADR)
    assert "外部消费者" in text
    assert "未审计" in text
