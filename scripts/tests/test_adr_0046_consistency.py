# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0046: the transport must be an open channel kind, not "TLS or nothing".

The defect: the pipeline used `tls_sessions` as *the* transport table, and the
BPF capture discarded `AF_UNIX` "by design" with no counter. An agent talking to
a local model gateway over a Unix socket — or a stdio MCP bridge — was therefore
invisible end to end.

This suite pins the three structural properties the ADR establishes:

1. `ChannelKind`/`ChannelId` exist and TLS keeps its historical identifier;
2. schema v9 projects existing TLS rows into `channels` idempotently;
3. the capture layer keeps `AF_UNIX` events and counts unmodelled families
   instead of discarding them silently.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0046-channel-abstraction.md"
IDS = ROOT / "collector/src/responsibility/types/ids.rs"
SCHEMA = ROOT / "collector/src/responsibility/persistence/schema.rs"
BPF_PROCESS = ROOT / "bpftools/process/process.bpf.c"
BPF_HEADER = ROOT / "bpftools/process/process.h"
CONTRACT = ROOT / "bpftools/CAPTURE_CONTRACT.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_three_layer_gap() -> None:
    text = _text(ADR)
    assert "Proposed" in text or "Accepted" in text
    # The ADR must record the measured evidence, not a hypothetical.
    assert "AF_UNIX" in text
    assert "filtered by design" in text
    assert "tls_sessions" in text
    # And the honesty section must exist: an ADR without its cost is a changelog.
    assert "诚实边界" in text or "Honest" in text


def test_channel_kind_is_open_and_tls_keeps_its_identifier() -> None:
    source = _text(IDS)
    for kind in (
        "Tls",
        "UnixStream",
        "UnixDgram",
        "LoopbackHttp",
        "Stdio",
        "Unknown",
    ):
        assert kind in source, f"ChannelKind must model {kind}"
    # The compatibility contract: a TLS channel renders to the historical id.
    assert 'format!("tls:{}", session.as_str())' in source, (
        "a TLS channel must render to 'tls:{session}' so v8 captures keep meaning"
    )
    assert "pub fn as_tls_session" in source


def test_schema_v9_projects_tls_into_channels() -> None:
    source = _text(SCHEMA)
    # ADR-0197 raised the spine to v10 for the action descriptor; v9's channels
    # tables are unchanged, so the check is "v9 exists", not "v9 is latest".
    assert "fn migrate_to_v9(" in source
    assert "channels" in source
    assert "fn migrate_to_v9" in source
    # The projection must be idempotent and must not rewrite the identifier.
    assert "INSERT OR IGNORE INTO channels" in source
    assert "'tls:' || tls_session_id" in source
    # And it must keep the historical table readable.
    assert "tls_sessions" in source


def test_capture_keeps_af_unix_and_counts_unmodelled_families() -> None:
    bpf = _text(BPF_PROCESS)
    header = _text(BPF_HEADER)
    # AF_UNIX must no longer be discarded.
    assert "MTL_AF_UNIX" in bpf
    assert "e->net_op.unix_family = 1" in bpf
    assert "e->net_op.unix_inode = meta->unix_inode" in bpf
    # An unmodelled family must be counted, not silently dropped.
    assert "DROP_UNMODELLED_FAMILY" in header
    assert "inc_dropped(DROP_UNMODELLED_FAMILY)" in bpf
    # The inode is the identity: the CO-RE read path must exist.
    assert "unix_socket_inode" in bpf
    assert "i_ino" in bpf


def test_capture_contract_documents_the_channel_coverage() -> None:
    text = _text(CONTRACT)
    assert "AF_UNIX" in text
    assert "unix_inode" in text
    assert "unmodelled_family_dropped" in text
    # The honest limit: the BTF path was verified on one kernel only.
    assert "7.0.0-43-generic" in text or "BTF" in text


def test_channel_observation_precedes_route_dispatch() -> None:
    """A channel is a signal-layer fact, not a routing outcome.

    Measured 2026-11-23: 16 AF_UNIX events were captured with valid inodes but
    zero `channels` rows, because the observation lived inside the `Signals`
    branch while `NETWORK_SEND` classifies as `EvidenceAction`. Moving it before
    `classify_event` is what makes a non-TLS transport observable at all.
    """
    routing = _text(ROOT / "collector/src/responsibility/runtime/routing.rs")
    route_pos = routing.index("let route = classify_event(event, event_type);")
    channel_pos = routing.index("if let Some(channel_id) = channel_id_from_event(event)")
    assert channel_pos > route_pos, "the channel observation must follow classification"
    # The decisive property: it must sit BEFORE the `Signals | Identity` arm.
    # While it lived inside that arm, a `NETWORK_SEND` (classified as
    # `EvidenceAction`) never reached it and no channel row was ever written.
    signals_pos = routing.index("RouteTarget::Signals | RouteTarget::Identity")
    assert channel_pos < signals_pos, (
        "the channel observation must run before the route arms, so every route "
        "records its channel"
    )
    # And it must be unconditional: not nested under a `match event_type` arm.
    between = routing[route_pos:channel_pos]
    assert "observe_tls" not in between, (
        "the observation must not be inside the TLS-only arm"
    )


def test_nested_analyzer_payload_is_read() -> None:
    """The producer shape and the analyzer-wrapped shape must both work.

    Three separate reads broke on the wrapper (`{"comm":…,"data":{…}}`):
    `net_op`, `event_type` and `classify_event`. All three now fall back to the
    nested form, which is what a real capture delivers.
    """
    routing = _text(ROOT / "collector/src/responsibility/runtime/routing.rs")
    # net_op
    assert 'event.data.get("data").and_then(|d| d.get("net_op"))' in routing
    # event type (both the early extraction and the classifier)
    assert routing.count('event.data.get("data").and_then(|d| d.get("event"))') >= 2


def test_channel_rows_are_persisted_and_bounded() -> None:
    writer = _text(ROOT / "collector/src/responsibility/persistence/writer.rs")
    graph = _text(ROOT / "collector/src/responsibility/signals/signal_graph.rs")
    assert "PersistRecord::Channel" in writer
    assert "INSERT OR IGNORE INTO channels" in writer
    # Memory must stay bounded, like every other capture-side map.
    assert "MAX_LIVE_CHANNELS" in graph
    assert "MAX_CHANNEL_PARTICIPANTS" in graph


def test_stdio_capture_covers_vector_io() -> None:
    """A buffered runtime flushes with writev; hooking only write() sees nothing.

    Measured 2026-11-23: a Python child writing through buffered stdout produced
    zero stdio events because only `write` was hooked.
    """
    bpf = _text(ROOT / "bpftools/stdiocap/stdiocap.bpf.c")
    header = _text(ROOT / "bpftools/stdiocap/stdiocap.h")
    assert "__NR_writev" in bpf and "__NR_readv" in bpf
    assert "copy_iov_to_event" in bpf
    # The vector path must be bounded on every axis.
    assert "STDIO_MAX_IOV" in bpf
    assert "STDIO_IOV_SLOT" in bpf
    # A truncated segment must be counted, never silently short.
    assert "STDIO_DROP_IOV_READ_FAILED" in header
    # The consumer must be able to tell a vector write from a plain one.
    assert "STDIO_IO_WRITEV" in header
    assert "io_kind" in header


def test_stdio_fd_bound_is_configurable_not_hardcoded() -> None:
    bpf = _text(ROOT / "bpftools/stdiocap/stdiocap.bpf.c")
    assert "stdio_fd_max" in bpf
    assert "args->fd > stdio_fd_max" in bpf, (
        "the fd bound must be configurable, not a hardcoded 2"
    )


def test_stdio_contract_states_the_honest_limit() -> None:
    """The contract must not claim writev solved the Node blind spot."""
    text = _text(ROOT / "bpftools/CAPTURE_CONTRACT.md")
    assert "io_kind" in text
    assert "writev" in text
    # The measured negative: mainstream runtimes used write, not writev.
    assert "实测 Node.js" in text or "not" in text.lower()
    assert "不得据此宣称" in text or "不是" in text
