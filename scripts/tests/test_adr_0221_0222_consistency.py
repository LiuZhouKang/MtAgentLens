# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0221/0222: two capability limitations were stale by several revisions.

Entry 31 claimed a 128 MiB ring buffer and listed the high-event-rate case as unknown;
ADR-0195 raised it to 512 MiB and measured 55,540/s peaks with zero drops, which answers
that question.

Entry 19 claimed schema v5; the spine reached v10 with `actions.fd` (ADR-0197).

Both share a shape: numbers and version identifiers live in prose with nothing tying them
to the code, so each code change can silently falsify a limitation. ADR-0211's gate caught
the first edit because it cited an ADR that did not exist yet — the first time that gate
caught a real mistake rather than looking plausible.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs" / "capabilities.json"
SCHEMA = ROOT / "collector/src/responsibility/persistence/schema.rs"
BPF = ROOT / "bpftools/process/process.bpf.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_ringbuf_entry_matches_the_code() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][31]
    assert "512 MiB" in entry
    assert "__uint(max_entries, 512 * 1024 * 1024);" in _text(BPF)


def test_the_schema_entry_matches_the_spine() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][19]
    latest = _text(SCHEMA).split("LATEST_SCHEMA_VERSION: i64 = ")[1].split(";")[0]
    assert f"Schema v{latest}" in entry, f"entry must name v{latest}"


def test_adr_0221_records_the_gate_catching_it() -> None:
    text = _text(ROOT / "docs" / "adr" / "0221-the-ringbuf-limitation-was-two-revisions-stale.md")
    assert "门禁第一次在实际工作中捕获我的错误" in text


def test_adr_0222_records_the_shared_shape() -> None:
    text = _text(ROOT / "docs" / "adr" / "0222-the-schema-limitation-said-v5-but-the-spine-is-v10.md")
    assert "散文里" in text
