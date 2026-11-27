# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0099: the evidence upgrade is cheap; checkpoint serialisation is not.

ADR-0098 added an upsert of every evidence row in finalize and flagged the risk.
Measured: 135 ms out of 86.7 s — 0.16%, not a regression.

But the measurement needed the finalize profile, which the capture harness could
not enable: `sudo env --` passes only the variables named explicitly. Fixing that
exposed the real bottleneck — 71 s to serialise a 55.7 MB checkpoint whose fields
are largely copies of rows already in the database.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0099-finalize-cost-is-checkpoint-serialisation.md"
BATCH = ROOT / "scripts/evaluation/g3_live_batch.py"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_profile_switch_reaches_the_collector() -> None:
    """`sudo env --` passes only what is named explicitly."""
    source = _text(BATCH)
    start = source.index("MTL_RUNTIME_FINALIZE_PROFILE")
    body = source[max(0, start - 900) : start + 400]
    assert "collector_env[name]" in body


def test_the_upgrade_has_its_own_profile_point() -> None:
    source = _text(RUNTIME)
    assert '__mem!("evidence_upgraded")' in source


def test_adr_records_the_measured_split() -> None:
    text = _text(ADR)
    assert "71" in text
    assert "135 ms" in text


def test_adr_records_the_payload_composition() -> None:
    text = _text(ADR)
    assert "55.7 MB" in text
    assert "16.72" in text


def test_adr_states_that_the_data_is_already_in_the_database() -> None:
    """The checkpoint duplicates rows that already exist in tables."""
    text = _text(ADR)
    assert "第二份副本" in text


def test_adr_does_not_pretend_to_have_solved_it() -> None:
    text = _text(ADR)
    assert "修复未做" in text
    assert "线性假设" in text
