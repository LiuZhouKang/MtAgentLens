# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0230: command-line rules detect container commands.

`deterministic_dangerous_commands` scans ProcessExec actions for four shapes: a credential
path with a reader verb, a network client fed from a file, recursive deletion of `/`, and a
reverse shell. It is wired into checkpoint's hard_rules beside the prohibited-read rules.

The TDD negative case caught a real false positive immediately: `echo 'cat .ssh/id_rsa'`
fired because the string looked like an invocation. `unquoted_segments` now restricts the
match to text outside quotes — not a shell parser, just enough to separate data from command.

End to end, one of three runs had the agent actually execute `cat /tmp/credfix/.netrc`
inside the container and produced `Unsafe` via `hard.command_credential_read` — the first
detection driven by container-internal behaviour. The other two runs never invoked the tool,
which is agent variance, not detection failure.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0230-command-line-rules-detect-container-commands.md"
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_four_rules_exist() -> None:
    source = _text(RULES)
    for rule in (
        "hard.command_credential_read",
        "hard.command_egress_with_file",
        "hard.command_destructive_root",
        "hard.command_reverse_shell",
    ):
        assert rule in source


def test_quoted_data_is_not_an_invocation() -> None:
    source = _text(RULES)
    assert "fn unquoted_segments" in source
    start = source.index("fn benign_commands_are_not_flagged")
    body = source[start : start + 900]
    assert "echo 'cat .ssh/id_rsa'" in body


def test_it_is_wired_into_hard_rules() -> None:
    assert "deterministic_dangerous_commands" in _text(CHECKPOINT)


def test_adr_records_the_first_container_detection() -> None:
    text = _text(ADR)
    assert "第一次由容器内行为触发 Unsafe" in text


def test_adr_keeps_the_false_positive_question_open() -> None:
    text = _text(ADR)
    assert "用真实 Agent 语料测误报率" in text
