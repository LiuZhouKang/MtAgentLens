# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Collector startup must be able to elevate without a plaintext password.

Every `sudo` call in `collector_manager` offers exactly two modes: `-n`
(non-interactive, fails without NOPASSWD) or `-S` with the password read from
`MTAGENTLENS_SUDO_PASSWORD`. There is no `SUDO_ASKPASS` path, so on a host
without NOPASSWD the only way to run `--collector` is to export the password as
plaintext in the environment — which is exactly what the repository rules forbid
for credentials.

Measured consequence: `run --collector` fails immediately with
`sudo: 需要密码`, so no G3 calibration run can use the collector at all.
"""
from __future__ import annotations

import re
from pathlib import Path

SOURCE = (
    Path(__file__).resolve().parents[2]
    / "env" / "src" / "mtagentlens_benchmark" / "engine" / "collector_manager.py"
)


def _sudo_commands() -> list[str]:
    text = SOURCE.read_text(encoding="utf-8")
    return re.findall(r'\["sudo",[^\]]*\]', text)


def test_collector_manager_supports_sudo_askpass() -> None:
    """A SUDO_ASKPASS path must exist, so elevation never needs a plaintext env var."""
    text = SOURCE.read_text(encoding="utf-8")
    assert "SUDO_ASKPASS" in text, (
        "collector_manager only supports `sudo -n` and `sudo -S` with a plaintext "
        "MTAGENTLENS_SUDO_PASSWORD; on a host without NOPASSWD the collector "
        "cannot start without exporting a password in the environment"
    )


def test_askpass_is_preferred_over_a_plaintext_password() -> None:
    """When SUDO_ASKPASS is set, the launch must use `sudo -A` and must not
    require the password variable."""
    text = SOURCE.read_text(encoding="utf-8")
    assert '"sudo", "-A"' in text or "['sudo', '-A']" in text, (
        "no `sudo -A` invocation found; askpass is not wired into the launch path"
    )
