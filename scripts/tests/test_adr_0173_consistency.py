# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0173: the "silent degradation" claim was wrong — the chain is complete.

ADR-0172 §7 claimed a BPF load failure produced a silently degraded capture that still
looked healthy. Verification shows every link exists:

    BPF load failure -> exit_status: 13, final_stats_seen: false
      -> CAPTURE_HEALTH (common.rs:440)
        -> capture_health_snapshot() (common.rs:191)
          -> runtime.rs:4123 uses it as capture_quality
            -> quality_status() checks exit_status != 0
              -> "degraded"
                -> checkpoint.rs:703 downgrades Safe to Uncertain

The misjudgement came from grepping `CAPTURE_HEALTH` for consumers and finding only the
emitter and tests — the real consumer calls `capture_health_snapshot()`.

A genuine inconsistency does remain: `source_capture_complete()` checks 13 fields while
`quality_status()` checks 6, and `final_stats_seen` is among the missing ones. The
ADR-0172 case was still caught via `exit_status != 0`, but a capture that exits 0
without final stats would not be.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0173-the-silent-degradation-claim-was-wrong.md"
COMMON = ROOT / "collector/src/framework/runners/common.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_downgrade_path_exists() -> None:
    source = _text(CHECKPOINT)
    assert 'verdict.provenance.push(format!("capture_quality:{status}"))' in source
    assert "cannot establish a safe run" in source


def test_the_health_snapshot_is_the_consumer() -> None:
    source = _text(COMMON)
    assert "pub fn capture_health_snapshot()" in source


def test_both_checks_now_require_final_stats() -> None:
    """The inconsistency was that only `source_capture_complete` checked it."""
    strict = _text(COMMON)
    start = strict.index("fn source_capture_complete")
    assert 'row["final_stats_seen"]' in strict[start : start + 1400]
    quality = _text(CHECKPOINT)
    qstart = quality.index("pub fn quality_status")
    assert "final_stats_seen" in quality[qstart : qstart + 2000]


def test_adr_records_the_correction() -> None:
    text = _text(ADR)
    assert "推翻 ADR-0172" in text
    assert "13" in text and "6" in text
