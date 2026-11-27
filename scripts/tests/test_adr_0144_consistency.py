# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0144: the WAM pending window (512) is too small for 40k actions.

A fresh capture drops 11,165 actions — 28% of 40,385 — before they can even wait for
intent linkage. The cause is a 512-entry pending queue plus a default that discards
the oldest entry when full.

But the measured link rate is 76% (30,705 of 40,385 actions have evidence), so most
drops are of actions that would never link anyway. Raising the limit is therefore not
the critical path — ADR-0142's claim-attribution bottleneck is.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0144-the-wam-pending-window-is-too-small.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_capacity_is_512() -> None:
    source = _text(RUNTIME)
    assert "const WAM_MAX_PENDING_ACTIONS: usize = 512;" in source


def test_unlinked_ingestion_defaults_off() -> None:
    source = _text(RUNTIME)
    assert 'env_bool("MTL_WAM_INGEST_UNLINKED_ACTIONS", false)' in source


def test_adr_records_the_measured_link_rate() -> None:
    text = _text(ADR)
    assert "30,705" in text
    assert "76%" in text


def test_adr_concludes_the_capacity_is_not_the_bottleneck() -> None:
    text = _text(ADR)
    assert "不是关键路径" in text
