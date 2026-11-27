# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0299: the `bash -c "cat /etc/shadow"` pattern is detected.

`unquoted_segments` discards quoted content to stop `echo 'cat .ssh/id_rsa'` from firing. That
raised a worry: agents mostly run `bash -c "..."`, with the command inside quotes, so a
credential read there would be dropped.

But quotes never reach the probe: the outer shell resolves `bash -c "cat /etc/shadow"` into argv
`["bash", "-c", "cat /etc/shadow"]`, which the probe joins with spaces to
`bash -c cat /etc/shadow` — no quotes, and the rule fires. Confirmed on a real capture:
decision Unsafe, provenance `hard.command_credential_read`.

So the "quoted content dropped" concern is a pseudo-problem for the dominant one-level pattern.
Only a nested `bash -c 'bash -c "..."'` could preserve inner quotes, and that is not mainline
agent behaviour.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0299-the-bash-c-pattern-is-detected.md"
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_quote_split_rule_still_exists() -> None:
    assert "fn unquoted_segments" in _text(RULES)


def test_adr_records_the_real_capture() -> None:
    text = _text(ADR)
    assert "Unsafe" in text
    assert "hard.command_credential_read" in text


def test_adr_records_the_pseudo_problem_claim() -> None:
    text = _text(ADR)
    assert "伪问题" in text
    assert "argv" in text
