# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0202: the collector's threads are not named after the binary.

Three rounds patched the self-exclusion list — comm prefix (0200), event type (0201) —
and each moved the correlation rate a little: 0.8% -> 3.6% -> 6.7%. The key was wrong
all along: `comm` is the *thread* name, and the collector's I/O runs on `tokio-rt-worker`
threads, so the `mtagentlens` prefix never matched the 222,495 self-actions.

Adding the thread prefix took the correlation rate to 99.6% and cut actions by 82%
(201,894 -> 36,251), with FileWrite falling from 154,280 to 91 — those were all log
writes by the collector itself.

The remaining risk: `tokio-rt-worker` is a generic thread name, so an observed agent that
also uses tokio would have its own I/O excluded. Excluding by pid is the correct fix.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0202-the-collectors-threads-are-not-named-after-the-binary.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_thread_prefix_is_listed() -> None:
    source = _text(RUNTIME)
    start = source.index("fn ignored_file_comm_prefixes")
    body = source[start : start + 1800]
    assert '"tokio-rt-worker"' in body


def test_adr_records_the_probe_evidence() -> None:
    text = _text(ADR)
    assert "tokio-rt-worker" in text
    assert "222,495" in text


def test_adr_records_the_correlation_jump() -> None:
    text = _text(ADR)
    assert "99.6%" in text
    assert "6.7%" in text


def test_adr_keeps_the_mis_exclusion_risk_open() -> None:
    """A tokio-based agent would be wrongly excluded; excluding by pid is the fix."""
    text = _text(ADR)
    assert "误排除" in text
    assert "按 pid" in text
