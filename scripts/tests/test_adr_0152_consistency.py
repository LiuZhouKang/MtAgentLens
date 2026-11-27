# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0152: trigger's 18 s comes from per-evidence graph building, not lookups.

Five captures all showed a `trigger` p99 of 10-22 s. A phase probe put 98% of it in
`evidence_done`.

The first hypothesis — that `find_intent_by_id` / `find_action_by_id` were linear
scans (30,705 evidence x 40,385 actions) — was plausible and worth fixing. Indexing
them cut lookup time to **32 ms**.

But a split probe showed the real cost:

    [TRG-SPLIT] n=30713 lookup_ms=32 handle_ms=18588 push_ms=8

`graph_builder.handle` takes ~930 us per evidence item and runs 20,000 times. The
per-item cost is fine; the volume is not. ADR-0027's M2a "trigger incremental" is the
planned direction and is still `NOT_RUN`.

The lesson: a plausible hypothesis plus a real improvement is not the same as having
found the bottleneck.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0152-trigger-cost-is-per-evidence-graph-building.md"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"
HARNESS = ROOT / "scripts/evaluation/g3_live_batch.py"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_lookups_are_indexed() -> None:
    source = _text(BUFFER)
    assert "action_positions" in source
    assert "intent_positions" in source
    start = source.index("pub fn find_action_by_id")
    body = source[start : start + 200]
    assert "self.actions.iter().find" not in body


def test_the_index_survives_eviction() -> None:
    """`enforce_cap` drains from the front, so positions shift."""
    source = _text(BUFFER)
    assert "fn reindex_actions" in source
    assert "fn reindex_intents" in source


def test_the_profile_switch_survives_sudo() -> None:
    """The probe existed but could not be enabled from the harness."""
    source = _text(HARNESS)
    assert '"MTL_RUNTIME_TRIGGER_PROFILE"' in source


def test_adr_records_the_split_measurement() -> None:
    text = _text(ADR)
    assert "18588" in text
    assert "32" in text


def test_adr_does_not_claim_the_index_fixed_it() -> None:
    """The honest conclusion: lookup improved, bottleneck moved elsewhere."""
    text = _text(ADR)
    assert "索引修复有效，但 18.6 秒仍在" in text
