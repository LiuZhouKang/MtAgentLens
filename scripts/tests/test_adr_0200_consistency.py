# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0200: the open/read asymmetry remains unexplained — recording data, not a theory.

ADR-0199 refuted the introspection-filter explanation: 4,094 opens reached the
dispatcher and 4,036 persisted (98.6%). So opens are not globally scarce.

Breaking the counts down by pid shows something else: two processes hold 99% of the
read/write volume (51,328 / 452,679 and 170 / 385,015) yet have 6 and 1 opens, while the
opens concentrate in entirely different processes (741, 710, 662...).

`should_report_file_ops` is one function at one call site for both opens and reads, so the
same pid should pass or fail both. It does not, and the reason is not yet found.

After two consecutive wrong inferences on this question, this round adds a diagnostic
counter and stops guessing.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0200-the-open-read-asymmetry-remains-unexplained.md"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_counter_exists() -> None:
    assert "DIAG_FILE_OPEN_REACHED" in _text(ROUTING)


def test_it_is_reported() -> None:
    assert '"file_open_reached"' in _text(RUNTIME)


def test_adr_records_the_asymmetry() -> None:
    text = _text(ADR)
    assert "51,328" in text
    assert "6**" in text or "| **2082747** | **6** |" in text


def test_the_collector_excludes_itself() -> None:
    """The fix for the asymmetry (ADR-0200 §8.1)."""
    source = _text(RUNTIME)
    start = source.index("fn ignored_file_comm_prefixes")
    body = source[start : start + 1600]
    for own in ("mtagentlens", "tls_capture", "process"):
        assert f'"{own}"' in body


def test_adr_stops_inferring() -> None:
    text = _text(ADR)
    assert "连续两轮在这个问题上推断错误" in text
    assert "不能再推断" in text
