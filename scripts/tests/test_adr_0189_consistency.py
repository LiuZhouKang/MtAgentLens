# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0189: the HTTP/2 end-to-end tests already existed — my "verification gap" was
wrong.

ADR-0188 §6.3 said the six http2 tests had not been checked for real-scenario coverage.
They had not — but there are not six tests. `grep '#[test]'` misses `#[tokio::test]`,
and the async tests are the strong ones: `record_session` spins up a real h2 client and
server, records both directions, and feeds the bytes to the parser.

`single_stream_request_and_response_are_projected` asserts method, path, protocol,
transport, stream id, status code and body. `cargo test --lib http2` reports 19 passed.

The hand-written HPACK test I added was redundant and broken, so it was removed.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0189-the-http2-tests-were-already-end-to-end.md"
HTTP2 = ROOT / "collector/src/framework/analyzers/http2.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_real_h2_harness_exists() -> None:
    source = _text(HTTP2)
    assert "async fn record_session" in source
    assert source.count("record_session(") > 5


def test_the_strong_assertions_are_there() -> None:
    source = _text(HTTP2)
    assert 'assert_eq!(request.data["protocol"], "HTTP/2")' in source
    assert 'assert_eq!(response.data["body"], "{\\"ok\\":true}")' in source


def test_my_broken_test_is_gone() -> None:
    source = _text(HTTP2)
    assert "a_well_formed_request_is_parsed_end_to_end" not in source


def test_adr_records_the_grep_lesson() -> None:
    text = _text(ADR)
    assert "tokio::test" in text
    assert "跑测试并读输出" in text
