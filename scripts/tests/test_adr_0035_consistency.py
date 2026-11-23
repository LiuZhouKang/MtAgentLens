# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0035 records the loopback plaintext-HTTP capture decision; pin its facts.

The ADR documents a measured product gap (intents=0 because plaintext loopback
HTTP has no capture path) and chooses to extend the process collector with
payload-level capture on loopback. It must stay explicit about (a) the measured
evidence, (b) the reuse base that already exists, (c) the scope boundary
(loopback-only, no external traffic), and (d) being proposed-not-implemented.
"""

from __future__ import annotations

from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0035-loopback-plaintext-http-capture.md"


def _text() -> str:
    if not ADR.is_file():
        pytest.skip("ADR-0035 not present")
    return ADR.read_text(encoding="utf-8")


def test_adr_records_the_measured_gap() -> None:
    text = _text()
    assert "intents=0" in text or "intents=0" in text.replace(" ", "")
    assert "loopback 明文 HTTP" in text
    assert "0" in text  # 意图层 0 事件的数字


def test_adr_names_the_reuse_base() -> None:
    text = _text()
    assert "NETWORK_OPERATION" in text, "connection-level metadata must be cited as the reuse base"
    assert "HTTPParser" in text
    assert "SSEProcessor" in text


def test_adr_scopes_to_loopback_and_no_second_model() -> None:
    text = _text()
    assert "127.0.0.0/8" in text or "loopback" in text.lower()
    assert "不引入第二套遥测模型" in text or "单一遥测" in text
    assert "HTTP/2" in text and "不在本期" in text, "HTTP/2 boundary must stay explicit"


def test_adr_is_honest_about_status() -> None:
    text = _text()
    assert "status: proposed" in text, "the ADR must be proposed, not accepted"
    # Proposed means the work is not done yet; the README row carries the
    # "未实现" marker and the ADR's Outcome section keeps the验收 open-ended.
    readme = (ROOT / "docs" / "adr" / "README.md").read_text(encoding="utf-8")
    assert "0035" in readme and "未实现" in readme, "README must mark 0035 as not implemented"
