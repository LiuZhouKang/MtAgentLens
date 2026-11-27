# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Every CLI option in every subcommand must carry a description.

ADR-0261 gated the *subcommand* list. The next layer is each subcommand's own `--help`: an
option with no description is an option a user has to guess at, and `record`/`trace` expose
dozens.

Measured on the current binary: all 11 subcommands describe every option. That is worth
pinning — clap renders a missing `///` as a bare flag with no text, and nothing else reports it.

The parser accepts both clap layouts: the compact one (`-p, --pid <PID>  Target PID`) and the
long one where the description sits on the following indented lines.
"""

from __future__ import annotations

import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / "collector/build/release/mtagentlens"

SUBCOMMANDS = [
    "ssl",
    "process",
    "stdio",
    "trace",
    "record",
    "system",
    "export-genai",
    "replay-sensitivity",
    "serve",
    "doctor",
    "top",
]

# clap indents a bare option by 2 spaces in the compact layout and by 6 in the long one
# where the description sits on the following lines.
_OPTION = re.compile(r"^ {2,6}((?:-\w, )?--[a-z-]+\S*(?: <[^>]+>)?)")


def _help_for(subcommand: str) -> list[str]:
    result = subprocess.run(
        [str(BINARY), subcommand, "--help"],
        capture_output=True,
        text=True,
        timeout=60,
        cwd=str(ROOT),
    )
    assert result.returncode == 0, f"{subcommand} --help failed: {result.stderr[:200]}"
    return result.stdout.splitlines()


def _options_without_description(lines: list[str]) -> list[str]:
    missing: list[str] = []
    in_options = False
    for index, line in enumerate(lines):
        if line.strip() == "Options:":
            in_options = True
            continue
        if not in_options:
            continue
        match = _OPTION.match(line)
        if match is None:
            continue
        if line[match.end() :].strip():
            continue
        following = lines[index + 1].strip() if index + 1 < len(lines) else ""
        # A long-layout description is any non-empty line that is not another option.
        if not following or _OPTION.match(lines[index + 1]):
            missing.append(match.group(1))
    return missing


def test_every_option_is_described() -> None:
    assert BINARY.is_file(), f"CLI binary missing: {BINARY}"
    offenders: list[str] = []
    for subcommand in SUBCOMMANDS:
        offenders.extend(
            f"{subcommand} {option}" for option in _options_without_description(_help_for(subcommand))
        )
    assert not offenders, "options with no --help description:\n" + "\n".join(offenders)
