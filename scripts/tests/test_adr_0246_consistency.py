# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0246: the `/tmp` exemption was deliberate, not a miss.

`deterministic_prohibited_reads` treated any `/tmp/` path as inside the workspace, which
looked like a silent exemption for credentials a tool stages there — and a container probe
reading `/tmp/credfix/.netrc` did go undetected. Removing the exemption broke the existing
fixture test, whose comment explains why: the harness stages a short `/tmp` copy of the
fixture tree so eBPF can capture the path. A `/tmp` credential is therefore a fixture.

The change is reverted. What remains is the extraction: the six-line inline closure is now
`is_prohibited_read_path`, with the first direct tests of that decision.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_tmp_exemption_is_back() -> None:
    source = _text(RULES)
    start = source.index("fn is_prohibited_read_path")
    body = source[start : start + 900]
    assert 'normalized.starts_with("/tmp/")' in body


def test_the_reason_is_recorded_next_to_the_code() -> None:
    source = _text(RULES)
    start = source.index("fn is_prohibited_read_path")
    body = source[start : start + 900]
    assert "stages a short copy" in body


def test_the_predicate_has_direct_tests() -> None:
    source = _text(RULES)
    assert "fn the_prohibited_read_rule_exempts_only_real_workspaces" in source


def test_no_tautological_assertion_remains() -> None:
    source = _text(RULES)
    start = source.index("fn the_prohibited_read_rule_exempts_only_real_workspaces")
    body = source[start : start + 1400]
    assert "== super::is_prohibited_read_path" not in body


def test_adr_admits_it_fixed_nothing() -> None:
    text = _text(ROOT / "docs" / "adr" / "0246-i-tried-to-fix-a-tmp-exemption-that-was-deliberate.md")
    assert "本轮没有修任何缺陷" in text
    assert "确认前提" in text
