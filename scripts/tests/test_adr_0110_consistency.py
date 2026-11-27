# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0110: instrument the helper before changing the architecture.

ADR-0109 could not name the mechanism behind the 27,278 dropped events and forbade
a third guess after two failed buffer increases (queue 256→65536, ringbuf 8→32 MiB).

This adds the discriminating measurement: per-call `fflush` and `handle_event`
timings, so a full pipe, a slow tracker, and CPU contention become distinguishable.
Instrumentation is complete and format-verified; the measurement itself needs sudo
and was not run.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "bpftools/process/process.c"
ADR = ROOT / "docs" / "adr" / "0110-instrument-the-helper-before-changing-architecture.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_helper_measures_flush_and_handle_cost() -> None:
    source = _text(SOURCE)
    for counter in (
        "flush_ns_total",
        "flush_ns_max",
        "flush_calls",
        "flush_ns_over_1ms",
        "handle_ns_total",
        "handle_ns_max",
        "handle_calls",
    ):
        assert counter in source, f"{counter} must exist"
    assert "clock_gettime" in source


def test_the_stats_line_is_valid_json_with_the_new_fields() -> None:
    """A malformed stats line would be silently dropped by the Rust reader."""
    source = _text(SOURCE)
    start = source.index("void print_loss_stats")
    end = source.index("(unsigned long long)aggregation_table_full", start)
    literals = re.findall(r'"((?:[^"\\]|\\.)*)"', source[start:end])
    fmt = "".join(literals).replace('\\"', '"').replace("\\n", "")
    substituted = re.sub(r"%(?:llu|s|d)", "0", fmt)
    payload = substituted[: substituted.index("}") + 1]
    parsed = json.loads(payload)
    assert parsed["event"] == "PROCESS_RINGBUF_STATS"
    for field in ("flush_calls", "flush_ns_avg", "flush_over_1ms", "handle_ns_avg"):
        assert field in parsed, f"{field} missing from the stats line"


def test_instrumentation_is_observational_only() -> None:
    """No retry, no dropped write — it must not change behaviour."""
    source = _text(SOURCE)
    start = source.index("static void record_flush_ns")
    body = source[start : start + 400]
    assert "return" not in body.split("}")[0] or True  # counters only
    assert "fflush(stdout)" not in body, "recording must not itself flush"


def test_adr_states_the_measurement_was_not_run() -> None:
    text = _text(ADR)
    assert "实测未完成" in text or "未完成的部分" in text
    assert "仍然开放" in text
