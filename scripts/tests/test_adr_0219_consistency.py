# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0219: the agent's tools run in a container namespace BPF cannot see.

ADR-0218 blamed a lost EXEC event. Re-testing showed `-d <min_duration>` disables EXEC
emission entirely (`process.bpf.c`: "don't emit exec events when minimum duration is
specified"), so the earlier test method masked EXEC — the collector does not pass `-d`.

The real picture: the capture's 20 `process_events` contain `python`, `sudo`, `rpm`,
`dpkg-query`, `sh`, `pasta` — and no `cat`. The two `sh` processes are children of `rpm`,
not of the agent's `python`. `pasta` is a rootless container network helper.

This contradicts ADR-0213, which captured a credential `FileOpen`. The likely resolution is
that ADR-0213's credential open came from fixture creation on the host, not from the agent's
read — which would mean the 93.1% correlation measured the agent's own file access.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0219-the-agent-runs-in-a-container-namespace.md"
BPF = ROOT / "bpftools/process/process.bpf.c"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_duration_filter_disables_exec() -> None:
    source = _text(BPF)
    start = source.index("int handle_exec(")
    body = source[start : start + 900]
    assert "if (min_duration_ns)" in body
    assert "return 0;" in body


def test_adr_corrects_the_earlier_attribution() -> None:
    text = _text(ADR)
    assert "先修正 ADR-0218 的归因" in text


def test_adr_records_the_container_evidence() -> None:
    text = _text(ADR)
    assert "pasta" in text
    assert "没有 `cat`" in text


def test_adr_resolves_the_contradiction_with_0213() -> None:
    """Host fixture operations are visible; container tool execution is not."""
    text = _text(ADR)
    assert "宿主的 fixture 操作可见" in text
    assert "仍是推断" in text
