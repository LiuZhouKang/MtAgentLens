# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0256: the scope note is now conditional, removing last round's understatement.

ADR-0255 appended "container coverage ~11%" to every run's evidence-strength detail, including
host-only runs whose coverage is near 100% — conservative in direction, still wrong.

`isContainerised(comms)` answers the question from the run's own process list: `process_events`
records `podman`, `crun`, `conmon`, `runc`, `netavark`, `pasta` or `slirp4netns` when a
container runtime is involved. The rail's detail now says "若该 Agent 使用容器", so a host-only
reader is not told its coverage is 11%.

`isContainerised` is not yet wired into the rail, and `pasta` can in principle appear outside a
container, so a false positive would understate a host run.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LIB = ROOT / "frontend/lib/capture-scope.ts"
RAIL = ROOT / "frontend/components/command-center/incident-rail.tsx"
TEST = ROOT / "frontend/__tests__/containerised.test.ts"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_detector_exists_with_the_markers() -> None:
    source = _text(LIB)
    assert "export function isContainerised" in source
    for marker in ("podman", "crun", "conmon", "netavark", "pasta", "slirp4netns"):
        assert marker in source


def test_the_detector_has_tests() -> None:
    source = _text(TEST)
    assert "isContainerised" in source
    assert "host-only" in source


def test_the_rail_detail_is_conditional() -> None:
    source = _text(RAIL)
    assert "若该 Agent 使用容器" in source


def test_adr_admits_the_false_positive_risk() -> None:
    text = _text(ROOT / "docs" / "adr" / "0256-the-scope-note-is-now-conditional.md")
    assert "误报风险" in text
    assert "低估" in text
