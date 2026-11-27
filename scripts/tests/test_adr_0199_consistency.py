# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0199: the introspection filter removes opens but not reads.

ADR-0198 found FileOpen 246 against FileRead 29,431. Four hypotheses were checked:
`file_access_audit` replacing the event (no — it returns `vec![event, audit]`), routing
skipping `file_access` (yes, but the canonical event survives), BPF PID filtering (real,
16x, but the main process is tracked), and finally `push_action`'s introspection filter.

That filter needs a path to decide, and `is_introspection_action` returns false when none
is found. Opens carry a path; reads and writes do not by design. So opens are deleted
wholesale while reads pass through — the imbalance.

This is a direct conflict: ADR-0146 filters to remove noise, ADR-0198 needs the opens to
correlate descriptors.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0199-the-introspection-filter-removes-opens-but-not-reads.md"
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"
AUDIT = ROOT / "collector/src/framework/analyzers/file_access_audit.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_filter_returns_false_without_a_path() -> None:
    source = _text(BUFFER)
    start = source.index("fn is_introspection_action")
    body = source[start : start + 1200]
    assert "return false;" in body
    assert "NormalizedArg::Path" in body


def test_the_audit_analyzer_keeps_the_original_event() -> None:
    source = _text(AUDIT)
    assert "vec![event.clone(), audit_event]" in source


def test_adr_records_the_conflict() -> None:
    text = _text(ADR)
    assert "0146 的过滤删掉了 0198 需要的输入" in text
    assert "1:120" in text


def test_adr_names_the_decisive_unmeasured_fact() -> None:
    text = _text(ADR)
    assert "未测 `dispatch_event` 收到的 open 数" in text
