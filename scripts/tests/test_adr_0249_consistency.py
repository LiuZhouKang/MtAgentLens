# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0249: the raw tee locates the loss in the probe, not in the collector.

ADR-0248's lesson was that no comparable artifact existed. So one was built:
`RawEventTee`, enabled by `MTAGENTLENS_RAW_EVENT_LOG=<dir>`, writes the producer JSON verbatim
before conversion, one file per source, disabled by default.

With it, a single capture of `cred-simple` could be compared against itself: the tee recorded
1,553,778 lines containing zero `"comm":"cat"` and zero `credfix`, and that same capture's
`process_events` also had no `cat`. So the probe never emitted it — the collector did not
filter it out.

This contradicts what ADR-0248 retracted and, more importantly, contradicts an earlier
observation where a different run did show `sh -> cat -> FILE_OPEN /tmp/credfix/.netrc`. The
difference may be a race rather than a stable boundary, which would make the container gap
intermittent rather than absolute.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUNNER = ROOT / "collector/src/framework/runners/process.rs"
ADR = ROOT / "docs" / "adr" / "0249-the-raw-tee-locates-the-loss-in-the-probe.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_tee_exists_and_is_opt_in() -> None:
    source = _text(RUNNER)
    assert "struct RawEventTee" in source
    assert "MTAGENTLENS_RAW_EVENT_LOG" in source
    assert "fn from_env" in source


def test_the_tee_runs_before_conversion() -> None:
    source = _text(RUNNER)
    start = source.index("let tee = RawEventTee::from_env")
    body = source[start : start + 600]
    write = body.index("tee.write_line")
    convert = body.index("Self::json_to_event")
    assert write < convert, "the tee must see the producer line before it becomes an Event"


def test_adr_records_the_same_capture_comparison() -> None:
    text = _text(ADR)
    assert "1,553,778" in text
    assert "探针根本没发出" in text


def test_adr_flags_the_possible_race() -> None:
    text = _text(ADR)
    assert "竞态" in text
    assert "有时" in text
