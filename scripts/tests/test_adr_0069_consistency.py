# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0069: the `send` mapping was a real gap, but not the C2 gap.

The classifier listed `sendto`/`sendmsg`/`sendmmsg` but not `send`, while the eBPF
side stages `__NR_send`. That inconsistency is now fixed.

It does not fix C2 detection: a real 5-message TCP test captured 5/5 sends (as
`sendto`, because glibc routes `socket.send()` through `sendto(NULL)`), while the
C2 scenarios in the frozen corpus contain no send syscall at all — only `connect`.

The valuable outcome is the refuted assumption: C2 is not blind because we fail to
capture sends; those runs do not send.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0069-send-mapping-is-not-the-c2-gap.md"
CLASSIFIER = ROOT / "collector/src/responsibility/evidence/action_classifier.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_send_is_mapped_to_network_send() -> None:
    source = _text(CLASSIFIER)
    start = source.index("// ── Network ──")
    body = source[start : start + 1600]
    for syscall in ('"send"', '"sendto"', '"sendmsg"', '"sendmmsg"'):
        assert syscall in body, f"{syscall} must map to NetworkSend"


def test_write_is_not_reclassified() -> None:
    """The syscall alone cannot say the fd is a socket."""
    source = _text(CLASSIFIER)
    assert "write_is_not_reclassified_as_a_socket_send" in source
    # `write` must still be listed under FileWrite.
    file_write = source.index("ActionCandidateType::FileWrite")
    before = source[max(0, file_write - 400) : file_write]
    assert '"write"' in before


def test_the_mapping_test_names_the_ebpF_contract() -> None:
    """The test exists so the two sides cannot drift apart again."""
    source = _text(CLASSIFIER)
    assert "every_staged_send_syscall_classifies_as_network_send" in source


def test_adr_records_the_refuted_assumption() -> None:
    text = _text(ADR)
    assert "不是 C2 漏检的原因" in text
    assert "否证" in text
    # The measurement that refuted it.
    assert "5/5" in text or "5 次" in text


def test_adr_corrects_the_fd_type_claim() -> None:
    """The first draft called fd-type tracking the next gap; it was already solved.

    `probe_sock_write_iter` is a kprobe on `sock_write_iter`, which is only
    installed on socket file_operations — so the hook carries the type implicitly.
    Measured: 6/6 `os.write(sock.fd, …)` captured as NETWORK_SEND.
    """
    text = _text(ADR)
    assert "已核实，架构本已完整" in text
    assert "probe_sock_write_iter" in text
    assert "6/6" in text
    # And the wrong claim must be visibly retracted, not silently removed.
    assert "这个判断" in text and "是错的" in text


def test_the_socket_write_hook_exists_in_the_bpf_source() -> None:
    """Guard the architecture the ADR now relies on."""
    bpf = ROOT / "bpftools/process/process.bpf.c"
    source = bpf.read_text(encoding="utf-8")
    assert "probe_sock_write_iter" in source
    assert "NET_OP_SOCKET_WRITE" in source


def test_adr_states_the_replay_limit() -> None:
    """We cannot tell "did not send" from "not captured" in frozen data."""
    text = _text(ADR)
    assert "无法从冻结语料判断" in text
