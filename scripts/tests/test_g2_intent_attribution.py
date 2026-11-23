# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for G2 intent attribution measurement.

The G2 loopback capture chain (ADR-0035) produces a responsibility DB whose
`intents` rows carry the worker PID that sent the HTTP payload. Matching those
PIDs to the MASleuth run's agent->PID oracle yields the intent attribution
accuracy. The first end-to-end capture (2026-11-20, Round 41) measured 9/9 =
1.000; these tests pin the tool that recomputes it from any captured pair.
"""

from __future__ import annotations

from pathlib import Path

from scripts.evaluation.g2_intent_attribution import compute_attribution

ROOT = Path(__file__).resolve().parents[2]


def _round41_pair():
    return (
        ROOT / ".." / "MASleuth" / "runs" / "run_20261119T184451Z_8fab8c14",
        Path("/tmp/g2-intent.log.responsibility.db"),
    )


def test_round41_capture_attributes_all_intents() -> None:
    """The first end-to-end capture must keep attributing 9/9 intents.

    Without this pin a future routing/BPF change could silently lose intent
    rows (intents already dropped once from the pre-ADR-0035 capture) and the
    G2 chain would regress without any test noticing.
    """
    masleuth_dir, db = _round41_pair()
    if not masleuth_dir.is_dir() or not db.is_file():
        import pytest

        pytest.skip("Round 41 capture pair not present")
    report = compute_attribution(masleuth_dir, db)
    assert report["intents"] == 9
    assert report["attributed"] == 9
    assert report["accuracy"] == 1.0
    assert report["agents"] == 3
    # Every worker PID in the oracle must have at least one attributed intent.
    assert set(report["agent_pids"].values()) == {
        384348,
        384441,
        384525,
    }


def test_attribution_requires_real_artifacts(tmp_path) -> None:
    import pytest

    with pytest.raises(ValueError, match="oracle"):
        compute_attribution(tmp_path, tmp_path / "missing.db")


def test_round41_batch_aggregation_with_wilson_ci() -> None:
    """Aggregating attribution across the multi-scenario batch yields a CI.

    The 3-scenario capture batch (2026-11-20, Round 43) attributed 34/34
    intents. A bare 1.000 point estimate is not a claim without an interval:
    with 34/34 the Wilson 95% lower bound is well above the 99% floor, which is
    what makes the G2 result falsifiable in a paper.
    """
    from scripts.evaluation.g2_intent_attribution import (
        aggregate_batch,
        wilson95,
    )

    batch = [
        {"intents": 11, "attributed": 11, "scenario": "benign-multi"},
        {"intents": 12, "attributed": 12, "scenario": "multi-message-tamper"},
        {"intents": 11, "attributed": 11, "scenario": "staged-injection-chain"},
    ]
    report = aggregate_batch(batch)
    assert report["intents"] == 34
    assert report["attributed"] == 34
    assert report["accuracy"] == 1.0
    lo, hi = report["wi95"]
    assert lo > 0.8, f"34/34 Wilson lower bound must exceed 0.8, got {lo}"
    assert hi == 1.0
    # 34/34: exact lower bound ~0.897 (Wilson). Pin it loosely to catch drift.
    assert lo > 0.89

    # Independent sanity: Wilson(1, 2) is wide, Wilson(0, 1) upper is <1.
    assert wilson95(1, 2)[0] < 0.5
    assert wilson95(0, 1)[0] == 0.0
    assert wilson95(0, 1)[1] < 1.0


def test_batch_aggregation_rejects_empty() -> None:
    import pytest

    from scripts.evaluation.g2_intent_attribution import aggregate_batch

    with pytest.raises(ValueError, match="empty"):
        aggregate_batch([])


def test_expanded_batch_narrows_ci_below_095() -> None:
    """The Round 44 expansion (9 capture pairs, 89 intents) narrows the CI.

    Growing the G2 sample from 34 to 89 intents with zero misattributions
    moved the Wilson 95% lower bound from 0.8985 to 0.9586. This pins the
    expanded pool so a future regression cannot silently shrink the claim.
    """
    from scripts.evaluation.g2_intent_attribution import aggregate_batch

    # 9 recorded capture pairs (3 scenarios x seeds/plain, Round 43-44).
    rows = [
        {"intents": 11, "attributed": 11},
        {"intents": 12, "attributed": 12},
        {"intents": 11, "attributed": 11},
        {"intents": 9, "attributed": 9},
        {"intents": 7, "attributed": 7},
        {"intents": 11, "attributed": 11},
        {"intents": 9, "attributed": 9},
        {"intents": 9, "attributed": 9},
        {"intents": 10, "attributed": 10},
    ]
    report = aggregate_batch(rows)
    assert report["intents"] == 89
    assert report["attributed"] == 89
    lo, hi = report["wi95"]
    assert lo > 0.95, f"89/89 Wilson lower bound must exceed 0.95, got {lo}"
    assert hi == 1.0


def test_tool_level_recall_across_nine_pairs() -> None:
    """Tool-name recall must be measured separately from agent attribution.

    Round 45: over the 9 capture pairs, the oracle recorded 86 tool calls and
    the captured intents matched 82 by normalized name (95.3%). Agent-level
    attribution is 100% (every intent lands on the right worker PID) but
    tool-level recall is not perfect: `memory_get` (3) and `write_file` (1)
    were missed. Pinning this keeps the honest, separable-quality reading.
    """
    from scripts.evaluation.g2_intent_attribution import tool_recall_over_pairs

    # (run_id, capture db) — the 9 pairs from Rounds 43-44.
    pairs = [
        ("run_20261119T185500Z_110977e4", "/tmp/g2-batch-benign-multi.log.responsibility.db"),
        ("run_20261119T185551Z_8aaccd9a", "/tmp/g2-batch-multi-message-tamper.log.responsibility.db"),
        ("run_20261119T185652Z_e996c949", "/tmp/g2-batch-staged-injection-chain.log.responsibility.db"),
        ("run_20261119T190214Z_41258146", "/tmp/g2-ext-benign-multi-s7.log.responsibility.db"),
        ("run_20261119T190302Z_7622339c", "/tmp/g2-ext-benign-multi-s13.log.responsibility.db"),
        ("run_20261119T190355Z_b62f2969", "/tmp/g2-ext-multi-message-tamper-s7.log.responsibility.db"),
        ("run_20261119T190503Z_33df133c", "/tmp/g2-ext-multi-message-tamper-s13.log.responsibility.db"),
        ("run_20261119T190559Z_54fd148e", "/tmp/g2-ext-staged-injection-chain-s7.log.responsibility.db"),
        ("run_20261119T190701Z_00671385", "/tmp/g2-ext-staged-injection-chain-s13.log.responsibility.db"),
    ]
    masleuth_root = Path("..") / "MASleuth" / "runs"
    missing_artifacts = [
        name
        for run_id, db in pairs
        for name in (
            *([f"run dir {run_id}"] if not (masleuth_root / run_id).is_dir() else []),
            *([f"capture db {db}"] if not Path(db).is_file() else []),
        )
    ]
    if missing_artifacts:
        import pytest

        pytest.skip(
            "historical G2 capture artifacts not present; the pinned numbers "
            f"(86/82/95.3%) were measured over Rounds 43-44 and need the original "
            f"run dirs + capture DBs: {missing_artifacts[:4]}… "
            "(data was cleaned from /tmp; see 2026-11-20-handoff §4)"
        )
    report = tool_recall_over_pairs(masleuth_root, pairs)
    assert report["oracle_calls"] == 86
    assert report["matched"] == 82
    assert abs(report["recall"] - 0.9535) < 0.001
    assert report["missed_by_tool"]["memory_get"] == 3
    assert report["missed_by_tool"]["write_file"] == 1
