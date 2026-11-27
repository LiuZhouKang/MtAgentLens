# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0174: `quality_status` is now a superset of `source_capture_complete`.

Two functions judge capture completeness: `source_capture_complete` (usable for
experiments) and `quality_status` (may this run claim `Safe`). The second being looser
is dangerous — a capture can be unfit for experiments yet still license a safe verdict.

ADR-0173 closed `final_stats_seen`. This round did the systematic sweep and found only
two real gaps, `started` and `drain_complete`.

The first analysis claimed five gaps, but `attach_error`, `stderr_error` and `attached`
were already checked later in the function — the scan stopped too early. A duplicate
`attach_error` check added on that false premise was removed, and its test still passes
because the original check catches it.

With the full function bodies compared: `source_capture_complete` checks 13 fields,
`quality_status` checks 23, and nothing is in the first set but missing from the second.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0174-quality-status-is-now-a-superset.md"
COMMON = ROOT / "collector/src/framework/runners/common.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def _quality_status_body() -> str:
    source = _text(CHECKPOINT)
    start = source.index("pub fn quality_status")
    end = source.index("\n}\n", start)
    return source[start:end]


def test_quality_status_is_a_superset() -> None:
    common = _text(COMMON)
    start = common.index("fn source_capture_complete")
    end = common.index("pub fn capture_health_snapshot")
    strict = {a or b for a, b in re.findall(r'row\["(\w+)"\]|\.get\("(\w+)"\)', common[start:end])}
    quality = set(re.findall(r'\.get\("(\w+)"\)', _quality_status_body()))
    missing = strict - quality
    assert not missing, f"quality_status must cover every strict field, missing: {sorted(missing)}"


def test_the_two_new_checks_exist() -> None:
    body = _quality_status_body()
    assert '"started"' in body
    assert '"drain_complete"' in body


def test_the_duplicate_attach_check_is_gone() -> None:
    """It was added on the false five-gap analysis, then removed."""
    body = _quality_status_body()
    assert body.count('"attach_error"') == 1


def test_adr_records_the_misjudgement() -> None:
    text = _text(ADR)
    assert "扫描范围不足" in text
    assert "23" in text and "13" in text
