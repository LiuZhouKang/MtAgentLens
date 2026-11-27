# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0188: the capability file contradicted itself.

`docs/capabilities.json` said two opposite things about HTTP/2 in the same file:
`known_limitations[1]` claimed "HTTP/2 is not parsed", while `http2_transport` recorded
`real_capture_validation: PASS ... 144/144 request, 140/140 expected response`.

The code settles it: `http2.rs` is a full implementation with 6 tests, exported from
`mod.rs` and called from `http_parser.rs`. The limitation was stale.

Only the real part survives — HTTP/3/QUIC is still structurally unreachable because it
never goes through SSL_read/SSL_write.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs" / "capabilities.json"
HTTP2 = ROOT / "collector/src/framework/analyzers/http2.rs"
PARSER = ROOT / "collector/src/framework/analyzers/http_parser.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_limitation_no_longer_denies_http2() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][1]
    # The correction quotes the old text inside a "previously read" clause, so check
    # the leading assertion rather than the substring anywhere.
    assert entry.startswith("HTTP/2 **is** parsed")
    assert "previously read" in entry, "the correction must name what it replaced"


def test_the_real_gap_survives() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][1]
    assert "HTTP/3" in entry
    assert "structurally unreachable" in entry


def test_the_code_backs_the_correction() -> None:
    assert "Http2Parser" in _text(HTTP2)
    assert "looks_like_http2_start" in _text(PARSER)


def test_the_two_sections_agree() -> None:
    caps = json.loads(_text(CAPS))
    limitation = caps["known_limitations"][1]
    transport = caps["http2_transport"]
    assert "PASS" in str(transport.get("real_capture_validation"))
    assert "parsed" in limitation
