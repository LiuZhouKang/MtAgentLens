# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0257: the container marker list was missing `aardvark-dns`.

Scanning all 197 captures under /tmp for `process_events` comms showed 127-135 of them carry a
container marker (64-69%), which is plausible since MASleuth runs `run_shell` through podman.

Among the 48 without a marker, one carried `aardvark-dns` — podman's DNS helper, and a genuine
container signal that the list omitted. A targeted scan for dns/net/container/pod-like names
found only that one, so the list had a ~1% miss rate and no observed false positives.

The fix adds `aardvark-dns`. `docker`/`containerd`/`lxc` remain uncovered because this host has
no such runtime, and adding unverified names would violate the no-guessing rule.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LIB = ROOT / "frontend/lib/capture-scope.ts"
TEST = ROOT / "frontend/__tests__/containerised.test.ts"
ADR = ROOT / "docs" / "adr" / "0257-the-container-marker-list-was-missing-aardvark-dns.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_aardvark_dns_is_a_marker() -> None:
    assert "'aardvark-dns'" in _text(LIB)


def test_the_test_covers_it() -> None:
    assert "aardvark-dns" in _text(TEST)


def test_adr_records_the_measured_rates() -> None:
    text = _text(ADR)
    assert "197" in text
    assert "0/197" in text or "误报 0" in text


def test_adr_refuses_to_guess_docker_markers() -> None:
    text = _text(ADR)
    assert "不猜测" in text
