# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0255: the verdict now states its capture scope.

`capture_quality.status` reached the UI only via `/api/health` and was never displayed, and
nothing said that container-internal behaviour is covered roughly 11% of the time (ADR-0253).
A reader seeing "证据强度 75%" would take it as covering everything the agent did.

`frontend/lib/capture-scope.ts` turns that into one sentence; the incident rail's evidence
row now appends the scope limit to its detail. The static wording over-claims in the other
direction — it says "container coverage ~11%" even for a host-only agent, where coverage is
near 100% — because no `containerised` detection exists yet.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LIB = ROOT / "frontend/lib/capture-scope.ts"
RAIL = ROOT / "frontend/components/command-center/incident-rail.tsx"
TEST = ROOT / "frontend/__tests__/capture-scope.test.ts"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_helper_names_the_measured_rate() -> None:
    source = _text(LIB)
    assert "11%" in source
    assert "容器" in source


def test_the_rail_states_the_scope() -> None:
    """ADR-0256 made the sentence conditional, so a host-only run is not told 11%."""
    source = _text(RAIL)
    assert "容器内工具执行的覆盖率约 11%" in source
    assert "若该 Agent 使用容器" in source


def test_the_unit_test_covers_both_tones() -> None:
    source = _text(TEST)
    assert "degraded" in source
    assert "warning" in source


def test_adr_admits_the_static_wording_over_claims() -> None:
    text = _text(ROOT / "docs" / "adr" / "0255-the-verdict-now-states-its-capture-scope.md")
    assert "过度声明" in text
    assert "低估" in text
