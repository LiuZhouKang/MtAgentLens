# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0210: the stale HTTP/2 claim was in two entries, not one.

ADR-0188 corrected `known_limitations[1]` ("HTTP/2 is not parsed") because it contradicted
the `http2_transport` section of the same file. Entry 18 still ended with "HTTP/2,
HTTP/3/QUIC remain out of scope" — the identical error, untouched.

The check ADR-0188 ran looked per-section; it never searched the file for the same claim
after fixing it. That is the same shape as ADR-0200/0201: patch one list entry without
searching for its siblings.

This round also rejected adding `readv`/`writev` hooks, which the previous round proposed:
measured, vector I/O is 0% of file syscalls for both `bash`+`python` and `node`.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0210-the-stale-http2-claim-was-in-two-entries.md"
CAPS = ROOT / "docs" / "capabilities.json"


def _caps() -> dict:
    return json.loads(_text(CAPS))


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_no_limitation_claims_http2_is_out_of_scope() -> None:
    """The guard that would have caught both occurrences at once."""
    for index, entry in enumerate(_caps()["known_limitations"]):
        assert "HTTP/2, HTTP/3/QUIC" not in entry, (
            f"limitation {index} still lists HTTP/2 as out of scope"
        )


def test_the_real_gap_survives() -> None:
    caps = _caps()
    assert "HTTP/3" in caps["known_limitations"][18]
    assert "NONGOAL-01" in caps["known_limitations"][18]


def test_adr_records_the_sibling_search_failure() -> None:
    text = _text(ADR)
    assert "修了症状，没搜同类" in text


def test_adr_records_the_vector_io_measurement() -> None:
    text = _text(ADR)
    assert "向量 I/O 占 0%" in text
