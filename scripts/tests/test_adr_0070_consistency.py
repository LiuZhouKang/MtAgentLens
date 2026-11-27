# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0070: socket writes were already covered; C2 is blind for a deeper reason.

ADR-0069 §5.3 claimed `write`-to-socket was a coverage gap needing fd-type
tracking. That was wrong: `probe_sock_write_iter` is a kprobe on
`sock_write_iter`, which is only installed on socket file_operations, so the hook
carries the type implicitly. Measured 6/6 captured.

With observation complete, C2 still fails — because the scenario connects to
external hosts without sending, and benign runs make *more* external connections
(mean 14.1 vs C2's 8–9). The missing input is a network capability policy, not a
better feature.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0070-socket-write-was-already-covered.md"
BPF = ROOT / "bpftools/process/process.bpf.c"
JSON_H = ROOT / "bpftools/process/process_json.h"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_hook_is_a_socket_only_kprobe() -> None:
    """The type is implied by where the hook is installed, not by an fd map."""
    source = _text(BPF)
    start = source.index("probe_sock_write_iter")
    body = source[start : start + 1200]
    assert "sock_write_iter" in body
    assert "private_data" in body
    assert "NET_OP_SOCKET_WRITE" in body


def test_socket_write_is_reported_as_network_send() -> None:
    source = _text(JSON_H)
    start = source.index("net_event_name")
    body = source[start : start + 500]
    assert "NET_OP_SOCKET_WRITE" in body
    assert '"NETWORK_SEND"' in body


def test_adr_retracts_the_fd_type_claim_explicitly() -> None:
    text = _text(ADR)
    assert "这个判断是错的" in text
    assert "不需要 fd 类型追踪" in text


def test_adr_records_the_measured_capture() -> None:
    text = _text(ADR)
    assert "6/6" in text


def test_adr_records_the_benign_outnumbers_c2_finding() -> None:
    """The finding that closes the feature-engineering road for C2."""
    text = _text(ADR)
    assert "14.1" in text
    assert "良性的外部连接比 C2 更多" in text


def test_adr_names_the_missing_input() -> None:
    """The conclusion: a policy input, not a better feature."""
    text = _text(ADR)
    assert "策略输入" in text
    assert "职责边界" in text or "能力边界" in text


def test_adr_states_what_was_not_measured() -> None:
    text = _text(ADR)
    assert "未实测" in text or "未验证" in text
