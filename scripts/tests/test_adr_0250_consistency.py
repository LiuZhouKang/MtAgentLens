# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0250: probe start order decides container visibility.

ADR-0249 located the loss in the probe. Testing the obvious cause — timing — showed 4
seconds is plenty: starting `process -c python` manually four seconds before the collector
scenario yielded 7 `credfix` events and 58 `cat` events, including the full
`sh -> cat -> FILE_OPEN /tmp/credfix/.netrc` chain. The collector's own capture yields zero.

Comparing the EXEC comm sets explains it: the collector capture contains `crun` but not
`conmon`, while the manual capture contains both. `conmon` is the container monitor that
spawns the container's processes; if its EXEC predates the probe, it never enters the tracker,
and `should_track_process` then rejects its children.

So the gap is a start-order race in the container runtime layer, not a container boundary —
and it may be fixable by making PROCESS_SNAPSHOT cover already-running container runtimes.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0250-the-probe-start-order-decides-container-visibility.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_early_probe_result() -> None:
    text = _text(ADR)
    assert "**7**" in text and "**58**" in text


def test_adr_records_the_conmon_difference() -> None:
    text = _text(ADR)
    assert "`conmon`" in text
    assert "没有 `conmon`" in text


def test_adr_scopes_the_finding_to_start_order() -> None:
    text = _text(ADR)
    assert "不是「容器内不可观测」" in text or "不是\"容器内不可观测\"" in text


def test_adr_keeps_the_unverified_inference_open() -> None:
    text = _text(ADR)
    assert "父子关系是推断" in text
