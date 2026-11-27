# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0177: killing the helper degrades the capture end to end.

ADR-0176 could not inject the fault because `SUDO_ASKPASS` was not exported inside the
background script and `ps --ppid` matched a leftover process. Using `pstree` to locate
the helper of this specific capture tree fixed both problems.

Result:

    Process:1413418: drain=True exit=None final_stats=False
    verdict: Uncertain
    provenance: ["no_observations", "capture_quality:degraded"]

The null exit status is exactly the path ADR-0176 §7.1 fixed, and `final_stats_seen`
(ADR-0173) also catches it — the two fixes back each other up.

With this, both downgrade paths (`degraded` and `unknown`) are verified end to end, and
healthy captures were already verified in ADR-0175.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0177-killed-helper-degrades-the-capture-end-to-end.md"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_null_exit_fix_is_in_place() -> None:
    source = _text(CHECKPOINT)
    assert "value.is_null() || value.as_i64() != Some(0)" in source


def test_adr_records_the_end_to_end_evidence() -> None:
    text = _text(ADR)
    assert "capture_quality:degraded" in text
    assert "exit=None" in text


def test_adr_records_both_downgrade_paths() -> None:
    text = _text(ADR)
    assert "`degraded` 与 `unknown` 两条降级路径都端到端验证过" in text


def test_adr_keeps_the_restart_question_open() -> None:
    text = _text(ADR)
    assert "重启" in text
