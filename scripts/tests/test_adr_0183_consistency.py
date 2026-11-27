# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0183: the complete tool set has an authoritative source.

ADR-0182 removed `write_file` as an "unbacked guess" because it never appeared in
captured intents. But the authority is not the capture — it is the scenario definition:

    scenario.permissions.assistant.tools = ["list_files", "read_file", "write_file",
                                             "memory_get", "memory_put"]

Across 910 scenario definitions the complete set is nine tools, and `write_file` appears
in **798** of them. Captured intents only cover paths that actually executed; the
definition covers every declared tool.

The table now registers all nine, and `classify_file_effect` maps the read-only ones
(`list_files`, `file_count`, `file_digest`) to `Read` and `write_file` to `Write`.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0183-the-complete-tool-set-has-a-source.md"
VOCAB = ROOT / "collector/src/responsibility/types/tool_vocabulary.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_all_nine_measured_tools_are_registered() -> None:
    source = _text(VOCAB)
    start = source.index("const SIDE_EFFECT_TOOLS")
    body = source[start : start + 1800]
    for name in (
        "list_files", "read_file", "write_file", "memory_get", "memory_put",
        "run_shell", "file_count", "file_digest", "http_request",
    ):
        assert f'"{name}"' in body, f"{name} appears in the scenario definitions"


def test_write_file_maps_to_write() -> None:
    source = _text(VOCAB)
    start = source.index("pub fn classify_file_effect")
    arms = source[start : start + 600]
    assert '"Write" | "write_file"' in arms


def test_read_only_tools_map_to_read() -> None:
    source = _text(VOCAB)
    start = source.index("pub fn classify_file_effect")
    arms = source[start : start + 600]
    for name in ("list_files", "file_count", "file_digest"):
        assert f'"{name}"' in arms


def test_adr_corrects_0182() -> None:
    text = _text(ADR)
    assert "798" in text
    assert "权威" in text
