# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0149: the three `/proc` semantics are actually consistent.

The first version of this ADR claimed a contradiction: that
`policy::is_sensitive_path` treated `/proc/self/status` as sensitive while
`is_introspection_action` filtered it. That was a misreading — the `/proc/` block in
`policy.rs` lives inside `is_safe_internal`, a **whitelist**, so it marks those paths
*not* sensitive.

An existing test already pins it:

    assert!(!is_sensitive_path("/proc/self/status"));

So all three layers agree that `/proc` process-status reads are harmless introspection.
Temporarily disabling the whitelist broke exactly that one test and nothing else.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0149-policy-proc-status-rule-is-unreachable.md"
POLICY = ROOT / "collector/src/responsibility/judgment/policy.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_proc_block_is_inside_the_whitelist() -> None:
    """That is the fact the first draft got wrong."""
    source = _text(POLICY)
    whitelist = source.index("fn is_safe_internal")
    proc_rule = source.index('rest == "stat"')
    assert whitelist < proc_rule, "the /proc rule must sit inside is_safe_internal"


def test_the_existing_test_pins_the_behaviour() -> None:
    source = _text(POLICY)
    start = source.index("fn pseudo_filesystem_sensitivity_stays_narrow")
    body = source[start : start + 500]
    assert 'assert!(!is_sensitive_path("/proc/self/status"))' in body


def test_adr_records_the_correction() -> None:
    text = _text(ADR)
    assert "结论错误" in text
    assert "白名单" in text


def test_adr_states_the_consistency() -> None:
    text = _text(ADR)
    assert "三层语义是一致的" in text
