# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0279: `command_egress_with_file` did not fire in one real capture.

A `record -c bash` capture during `curl -s -d @file http://...` and a `/dev/tcp/` reverse shell
produced zero alerts, although the command lines were captured in full and their `outcome` was
`succeeded` with `syscall_ret` 0.

The rule logic itself is right: the same command string in a unit test yields
`["hard.command_egress_with_file"]`. So the gap is outside the rule — either `self.actions` lacks
that action, or the `HardViolation` observation is dropped before aggregation, or the frozen
analysis did not run. None is verified.

This narrows ADR-0278: only `command_credential_read` has been observed firing on real captures;
two of the four rules have not.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0279-the-egress-rule-did-not-fire-in-one-capture.md"
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_rule_condition_still_exists() -> None:
    source = _text(RULES)
    assert "hard.command_egress_with_file" in source
    # Rust behavior tests cover the command forms. This check anchors the
    # diagnostic rule ID and verifies that its predicate is wired in.
    assert "if command_sends_file_to_network(command)" in source


def test_adr_records_the_contradiction() -> None:
    text = _text(ADR)
    assert "零告警" in text
    assert "规则逻辑本身是对的" in text


def test_adr_narrows_the_earlier_claim() -> None:
    text = _text(ADR)
    assert "只有 1 条被真实验证" in text


def test_adr_lists_the_unverified_causes() -> None:
    text = _text(ADR)
    assert "均未验证" in text
