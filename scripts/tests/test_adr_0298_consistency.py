# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0298: including credential directories would break precision, so it is not done.

ADR-0297 raised the idea of matching credential *directories* (`.ssh/`, `.aws/`) to catch
`tar ~/.ssh/`. Measuring seven representative commands showed 3 of 4 resulting fires would be
false positives — two legitimate backups and a read of the non-secret `known_hosts` — while the
genuine `cp -r ~/.ssh /tmp/` (no trailing slash) still slipped through.

So the change is declined on evidence. The remaining gap (archiving a directory) is partly
covered elsewhere: `hard.command_egress_with_file` catches `curl -d @file`, and host-side file
reads catch on-disk access.

A concrete warning is recorded: any future attempt to match directories must first exclude
`known_hosts` and public keys.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"
ADR = ROOT / "docs" / "adr" / "0298-including-credential-directories-would-break-precision.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_no_directory_matching_was_added() -> None:
    """The decision was to decline; the credential needles stay specific files."""
    source = _text(RULES)
    needles = source[source.index("CREDENTIAL_READS") : source.index("CREDENTIAL_READS") + 400]
    # A bare `".ssh/"` list entry would mean directories are matched; specific files are fine.
    assert '".ssh/"' not in needles
    assert '".aws/"' not in needles
    assert '".ssh/id_rsa"' in needles  # the specific files remain


def test_adr_records_the_measurement() -> None:
    text = _text(ADR)
    assert "3 条是误报" in text
    assert "4 条触发里" in text


def test_adr_records_the_known_hosts_warning() -> None:
    text = _text(ADR)
    assert "known_hosts" in text
    assert "必须先排除" in text
