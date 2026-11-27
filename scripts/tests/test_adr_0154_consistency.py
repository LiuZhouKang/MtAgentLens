# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0154: three exclusions, and a bounded copy that is waste but not a bottleneck.

After ADR-0153 cut `handle` from 18,268 ms to 112 ms, ~190 ms of `evidence_done`
remained unexplained. Three hypotheses were measured and rejected:

| hypothesis                            | measured        |
|---------------------------------------|-----------------|
| `.cloned()` of Intent/Action per item | 18-19 ms        |
| `agent_ids` collection                | 2-5 ms          |
| `drain` + `review_evidence.extend`    | 0 ms            |

`review_evidence` did have a real waste: it cloned all 30,777 drained items then
immediately dropped 20,777 of them. Bounding the copy to the last 10,000 keeps the
semantics (`enrich_candidate_outcomes` queries by candidate id) but the measured
change is 0 ms — it was never the bottleneck.

Recording an exclusion is a result: the next person need not redo it.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0154-three-exclusions-and-a-bounded-copy.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_copy_is_bounded() -> None:
    source = _text(RUNTIME)
    assert "evidence_snapshot[keep_from..].iter().cloned()" in source


def test_the_old_unbounded_extend_is_gone() -> None:
    source = _text(RUNTIME)
    assert "self.review_evidence.extend(evidence_snapshot.iter().cloned())" not in source


def test_adr_records_all_three_exclusions() -> None:
    text = _text(ADR)
    assert "18–19 ms" in text or "18-19 ms" in text
    assert "2–5 ms" in text or "2-5 ms" in text
    assert "0 ms" in text


def test_adr_does_not_claim_a_speedup() -> None:
    """The copy fix is memory hygiene, not performance."""
    text = _text(ADR)
    assert "不宣称性能改善" in text
    assert "不是瓶颈" in text
