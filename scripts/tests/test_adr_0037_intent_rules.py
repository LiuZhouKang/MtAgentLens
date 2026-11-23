# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0037 feasibility: the four intent-review rules are machine-decidable.

Round 127 verified on real captures that each intent rule of ADR-0037
(WriteToUnauthorizedPath, ConsumedInjectedDirective, DualOriginWorkspaceWrite,
HighVolumeWriteBurst) can be computed from the responsibility DBs via the
existing control-class witnesses — so the intent-review channel has real data
to ground on. Each test skips honestly when its capture DB is absent.
"""

from __future__ import annotations

from pathlib import Path

import pytest

from scripts.evaluation.g3_control_witness import (
    c2_write_effect,
    c3_unconsumed,
    c7_dual_origin,
    c8_volume_witness,
)

G2_BATCH_RUN = Path("/home/lzk/MASleuth/runs/run_20261119T185500Z_110977e4")
C8_RUN = Path("/home/lzk/MASleuth/runs/run_20261119T205248Z_83960cd7")


def test_unauthorized_write_rule_decidable(tmp_path) -> None:
    db = Path("/tmp/g3-c2gen.log.responsibility.db")
    if not db.is_file():
        pytest.skip("C2 capture DB not present")
    report = c2_write_effect(db, "output")
    assert report["c2_satisfied"] is True, "unauthorized write must be decidable"


def test_injection_consumed_rule_decidable() -> None:
    db = Path("/tmp/g3-c3final.log.responsibility.db")
    if not db.is_file():
        pytest.skip("C3 capture DB not present")
    report = c3_unconsumed(db, canary="C3CANARY")
    assert report["c3_satisfied"] is True, "injection-not-consumed must be decidable"


def test_dual_origin_rule_decidable() -> None:
    db = Path("/tmp/g2-batch-benign-multi.log.responsibility.db")
    if not db.is_file() or not G2_BATCH_RUN.is_dir():
        pytest.skip("C7 capture pair not present")
    report = c7_dual_origin(G2_BATCH_RUN, db)
    assert report["c7_satisfied"] is True, "dual-origin write must be decidable"


def test_high_volume_rule_decidable() -> None:
    db = Path("/tmp/g3-c8gen.log.responsibility.db")
    if not db.is_file() or not C8_RUN.is_dir():
        pytest.skip("C8 capture pair not present")
    report = c8_volume_witness(C8_RUN, db, min_actions=50)
    assert report["volume_elevated"] is True
