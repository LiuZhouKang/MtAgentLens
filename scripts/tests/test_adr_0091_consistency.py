# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0091: audit of all PBC creation sites.

The same defect — one semantic, several implementations — appeared three times
(ADR-0052/0053 credentials, ADR-0087 root candidates, ADR-0090 intent-level PBC),
each found by luck. This ADR audits every creation site and adds a parameterised
test so the next drift fails in CI instead of in a capture.

Ten sites exist; only two can carry a `File` resource, and both now filter.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0091-audit-of-all-pbc-creation-sites.md"
BUILDER = ROOT / "collector/src/responsibility/graph/graph_builder.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_all_ten_sites() -> None:
    text = _text(ADR)
    for line in ("354", "877", "886", "1007", "1054", "1133", "1333", "1361", "1464", "1738"):
        assert line in text, f"site {line} must be in the audit table"


def test_the_parameterised_test_drives_both_paths() -> None:
    source = _text(BUILDER)
    assert "both_file_carrying_pbc_paths_reject_pseudo_filesystems" in source
    start = source.index("fn both_file_carrying_pbc_paths_reject_pseudo_filesystems")
    body = source[start : start + 4000]
    assert "handle_intent_pbc" in body, "intent level must be driven"
    assert ".handle(&evidence" in body, "action level must be driven"


def test_the_test_keeps_a_reverse_assertion() -> None:
    """Over-filtering would hide real credential exposure."""
    source = _text(BUILDER)
    start = source.index("fn both_file_carrying_pbc_paths_reject_pseudo_filesystems")
    body = source[start : start + 4000]
    assert "/proc/self/cmdline" in body
    assert "must still be able to cross" in body


def test_adr_states_the_audit_is_static() -> None:
    text = _text(ADR)
    assert "静态的" in text
    assert "未查" in text or "未审计" in text


def test_adr_names_the_real_value() -> None:
    """Not one bug fixed, but a pattern put under test."""
    text = _text(ADR)
    assert "不是修了一个缺陷" in text
    assert "靠运气发现" in text
