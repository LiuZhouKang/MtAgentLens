# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0265: the stale HTTP/2 claim lived in four more places.

ADR-0264 fixed section 9 of the observability matrix and noted that the same claim had already
been corrected twice in `capabilities.json`. Searching the whole tree found four more
occurrences: three rows of the matrix (the AgentSight comparison, the OpenClaw row, and Claude
Code's blind-spot list) and a note in the rust-capture-scale research doc.

Each said HTTP/2 was not parsed, which ADR-0024 disproved with real captures (144/144 requests,
140/140 responses). The lesson is ADR-0210's, applied a third time: fix one occurrence, then
search for its siblings in the same pass.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MATRIX = ROOT / "docs/research/agent-observability-matrix.md"
SCALE = ROOT / "docs/research/2026-11-15-rust-capture-scale.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_matrix_no_longer_asserts_no_http2() -> None:
    text = _text(MATRIX)
    assert "MtAgentLens 当前只重组 HTTP/1.1" not in text
    assert "候选（Node 导出 `SSL_*`；HTTP/2 不重组）" not in text


def test_the_matrix_records_http2_support() -> None:
    text = _text(MATRIX)
    assert text.count("ADR-0024") >= 3


def test_the_scale_doc_flags_its_own_stale_phrase() -> None:
    text = _text(SCALE)
    assert "那句话本身已过时" in text


def test_no_doc_still_states_http2_is_unparsed() -> None:
    """The definitive check: no doc asserts it as current fact."""
    offenders: list[str] = []
    for path in (ROOT / "docs").rglob("*.md"):
        text = path.read_text(encoding="utf-8", errors="replace")
        for marker in ("MtAgentLens 当前只重组 HTTP/1.1", "agtap 只重组 HTTP/1.1；主流"):
            if marker in text and "~~" not in text:
                offenders.append(f"{path.name}: {marker}")
    assert not offenders, "stale HTTP/2 claims remain:\n" + "\n".join(offenders)
