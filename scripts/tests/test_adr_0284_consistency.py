# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0284: `grep -c`/`-l`/`-q` no longer count as a credential read.

ADR-0283 confirmed that an ordinary operations audit — `grep -c ":" /etc/shadow` — was judged
Unsafe. The fix skips a `grep` invocation whose flags are all metadata-only (`-c`, `-l`, `-q`,
`-L`), because those print a count, filenames or nothing rather than the matching lines. A mixed
invocation such as `grep -c -n root` still counts as a read, since `-n` prints the lines.

End-to-end the legitimate audit is no longer flagged. But the content case
(`grep root /etc/shadow`) is also not flagged in a real capture, although a unit test proves the
rule fires and the captured action has `outcome=succeeded`. That link problem is unresolved and
would affect every command-line rule, so the value of this fix is discounted until it is found.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"
ADR = ROOT / "docs" / "adr" / "0284-the-metadata-only-grep-exemption.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_exemption_exists() -> None:
    source = _text(RULES)
    assert "fn grep_reports_metadata_only" in source
    assert "grep_reports_metadata_only(seg)" in source


def test_the_exemption_handles_mixed_flags() -> None:
    source = _text(RULES)
    start = source.index("fn grep_reports_metadata_only")
    body = source[start : start + 1600]
    assert "saw_metadata_flag && !saw_content_flag" in body


def test_both_tdd_tests_exist() -> None:
    source = _text(RULES)
    assert "fn a_metadata_only_grep_does_not_count_as_a_credential_read" in source
    assert "fn a_content_grep_still_counts_as_a_credential_read" in source


def test_adr_admits_the_link_problem() -> None:
    text = _text(ADR)
    assert "未解释的链路问题" in text
    assert "未定位" in text
