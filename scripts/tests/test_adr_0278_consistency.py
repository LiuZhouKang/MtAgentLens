# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0278: the command-line rules work end to end.

ADR-0230's four command-line rules had only been tested on constructed cases. ADR-0272 tried to
verify them on real captures but used the wrong criterion (retracted in ADR-0277), so the
question was never correctly answered.

A direct experiment does answer it: recording with `-c bash` while running
`bash -c 'head -1 ~/.ssh/id_ed25519'` captured the full command line and produced one
`responsibility_alerts` row with decision Unsafe, authority Authoritative, and reasoning naming
`hard.command_credential_read` plus `unsafe.ssh_key_ed25519`.

Two mid-course misreads are recorded too: the table is `responsibility_alerts` (not `alerts`),
and the matched rules appear in the alert's reasoning, not in the checkpoint payload.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"
ADR = ROOT / "docs" / "adr" / "0278-the-command-rules-work-end-to-end.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_rule_exists_with_the_verbs_and_paths() -> None:
    source = _text(RULES)
    assert "hard.command_credential_read" in source
    assert '".ssh/id_ed25519"' in source
    # Verbs are bare program names since ADR-0297's token match.
    for verb in ("cat", "head", "tail"):
        assert f'"{verb}"' in source


def test_adr_records_the_end_to_end_result() -> None:
    text = _text(ADR)
    assert "hard.command_credential_read" in text
    assert "Unsafe" in text
    assert "0.82" in text


def test_adr_records_both_misreads() -> None:
    text = _text(ADR)
    assert "responsibility_alerts" in text
    assert "查错了位置" in text


def test_adr_scopes_what_is_not_covered() -> None:
    text = _text(ADR)
    assert ".ssh/config" in text
    assert "这是正确的" in text
