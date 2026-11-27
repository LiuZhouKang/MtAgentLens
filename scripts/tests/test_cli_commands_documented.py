# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The architecture doc's CLI list must match `mtagentlens --help`.

`docs/architecture.md` named nine subcommands while the binary exposes eleven: `serve` and
`top` were added and the sentence was not updated. A reader following the doc would not know
either exists — and `top` is the live dashboard, `serve` the way to browse a finished run.

ADR-0261 gated that every subcommand has a *description*; this gate keeps the *documented list*
in sync with the real one.
"""

from __future__ import annotations

import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / "collector/build/release/mtagentlens"
ARCH = ROOT / "docs/architecture.md"


def _actual_commands() -> set[str]:
    result = subprocess.run(
        [str(BINARY), "--help"], capture_output=True, text=True, timeout=60, cwd=str(ROOT)
    )
    assert result.returncode == 0, f"--help failed: {result.stderr[:200]}"
    text = result.stdout
    start = text.index("Commands:")
    rest = text[start:]
    end = rest.find("\nOptions:")
    section = rest[: end if end >= 0 else len(rest)]
    names = set(re.findall(r"^  ([a-z][a-z0-9-]*)\s{2,}", section, re.MULTILINE))
    # `help` is clap's own, not a project subcommand.
    names.discard("help")
    return names


def _documented_commands() -> set[str]:
    text = ARCH.read_text(encoding="utf-8")
    line = next(
        line for line in text.splitlines() if line.startswith("CLI 主命令为")
        or "`record`、`trace`" in line
    )
    # The list continues on the following lines until the closing sentence.
    start = text.index(line)
    block = text[start : start + 600]
    names = set(re.findall(r"`([a-z][a-z0-9-]*)`", block))
    # `help` is clap's own subcommand and is mentioned in the prose; it is not one of ours.
    names.discard("help")
    return names


def test_the_documented_list_matches_the_binary() -> None:
    assert BINARY.is_file(), f"CLI binary missing: {BINARY}"
    actual = _actual_commands()
    documented = _documented_commands()
    assert actual, "could not parse the Commands section"
    missing = sorted(actual - documented)
    extra = sorted(documented - actual)
    assert not missing, f"subcommands missing from docs/architecture.md: {missing}"
    assert not extra, f"docs/architecture.md names subcommands that do not exist: {extra}"


def test_the_new_commands_are_named() -> None:
    documented = _documented_commands()
    assert "serve" in documented
    assert "top" in documented
