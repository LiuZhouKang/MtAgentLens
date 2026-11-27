# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Every CLI subcommand must carry a non-empty description in `--help`.

ADR-0260 found `serve` described as "Check that this host can run MtAgentLens (kernel,
privileges, probes, agents)" — doctor's job — while `doctor` itself had no `///` comment and
therefore no description at all. A copy-paste had moved one onto the other, and nothing
noticed: `--help` is prose, so no compiler or linter flags it.

`--help` is the first thing a user meets, and `doctor` is the command to run before deploying.
A blank description hides it. This gate parses the Commands section and requires a non-empty
description for each entry.
"""

from __future__ import annotations

import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / "collector/build/release/mtagentlens"


def _help_output() -> str:
    if not BINARY.is_file():
        raise AssertionError(f"CLI binary missing: {BINARY}")
    result = subprocess.run(
        [str(BINARY), "--help"],
        capture_output=True,
        text=True,
        timeout=60,
        cwd=str(ROOT),
    )
    assert result.returncode == 0, f"--help failed: {result.stderr[:200]}"
    return result.stdout


def _commands_section(help_text: str) -> str:
    start = help_text.index("Commands:")
    rest = help_text[start + len("Commands:") :]
    end = rest.find("\nOptions:")
    return rest[: end if end >= 0 else len(rest)]


def _entries(section: str) -> list[tuple[str, str]]:
    """Return `(name, description)` for each `  <name>  <description>` row."""
    entries: list[tuple[str, str]] = []
    for line in section.splitlines():
        match = re.match(r"^  ([a-z][a-z0-9-]*)\s{2,}(.*)$", line)
        if match:
            entries.append((match.group(1), match.group(2).strip()))
    return entries


def test_every_subcommand_has_a_description() -> None:
    entries = _entries(_commands_section(_help_output()))
    assert len(entries) >= 10, f"expected the full command list, parsed {entries}"
    missing = [name for name, description in entries if not description]
    assert not missing, f"subcommands with no --help description: {missing}"


def test_serve_and_doctor_describe_themselves() -> None:
    """The pair ADR-0260 fixed must not regress into each other's text."""
    entries = dict(_entries(_commands_section(_help_output())))
    assert "Read-only web server" in entries["serve"]
    assert "Check that this host can run" in entries["doctor"]
    assert "Check that this host can run" not in entries["serve"]
