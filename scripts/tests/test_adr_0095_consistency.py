# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0095: evidence was never upgraded to Authoritative.

Phase 1 writes `correlation_evidence` as Provisional; the finalize path rewrites
claims and alerts with the authoritative phase but never evidence. Since
`get_authoritative_evidence` filters on `phase LIKE 'Authoritative%'`, it always
returned nothing and replay's evidence-parity check silently did nothing
(`evidence_persisted=0`).

A check that never fails is worse than no check: it grants false confidence.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0095-evidence-was-never-upgraded-to-authoritative.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"
READER = ROOT / "collector/src/responsibility/persistence/reader.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_finalize_upgrades_evidence() -> None:
    source = _text(RUNTIME)
    # ADR-0098 moved this to the correct function and marker; the capability this
    # ADR introduced is still the upgrade itself.
    marker = "Upgrade evidence to the authoritative phase (ADR-0098)"
    assert marker in source
    start = source.index(marker)
    body = source[start : start + 1600]
    assert "PersistRecord::Evidence(upgraded)" in body
    assert "authoritative_phase" in body


def test_the_reader_filters_on_the_authoritative_phase() -> None:
    """Guard the SQL the upgrade has to satisfy."""
    source = _text(READER)
    start = source.index("pub fn get_authoritative_evidence")
    body = source[start : start + 600]
    assert "phase LIKE 'Authoritative%'" in body


def test_the_upgrade_path_is_pinned_by_a_test() -> None:
    source = _text(READER)
    assert "authoritative_evidence_is_readable_after_an_upgrade_write" in source


def test_adr_records_the_silent_failure_mechanism() -> None:
    text = _text(ADR)
    assert "永远返回空" in text
    assert "从不失败的检查" in text


def test_adr_records_the_measured_improvement() -> None:
    text = _text(ADR)
    assert "20,718" in text
    assert "20,704" in text


def test_adr_states_the_unexplained_remainder_and_cost() -> None:
    text = _text(ADR)
    assert "未诊断" in text
    assert "性能成本" in text
