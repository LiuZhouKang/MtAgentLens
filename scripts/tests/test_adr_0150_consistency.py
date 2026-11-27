# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0150: `live_actionable` must reflect the snapshot, not a constant.

Six rounds traced WAM's zero contribution from code alone. Auditing
`docs/capabilities.json` surfaced a fact those rounds missed: a G4 capture on
2026-11-20 produced "1x Unsafe/R1 actionable", so WAM *does* work once an authority
snapshot is configured.

Yet `runtime.rs` hardcoded `"live_actionable": false`, so the field denied it. A
reader could not tell "no actionable finding" from "the field is not wired".

`kernel.rs`'s "hard constant" comment described the *constraint* (without authority it
cannot be true), not a permanent value — which is why the fix is to read the snapshot.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0150-live-actionable-must-reflect-the-snapshot.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"
CAPS = ROOT / "docs" / "capabilities.json"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_field_is_computed_not_constant() -> None:
    source = _text(RUNTIME)
    assert '"live_actionable": Self::live_actionable_of(snapshot)' in source
    # No *code* assigns the literal; only the explanatory comment mentions it.
    code_lines = [
        line for line in source.splitlines()
        if '"live_actionable": false' in line and not line.lstrip().startswith("///")
        and not line.lstrip().startswith("//")
    ]
    assert not code_lines, f"the literal must not be assigned: {code_lines}"


def test_the_helper_reads_actionable_assessments() -> None:
    source = _text(RUNTIME)
    start = source.index("fn live_actionable_of(")
    body = source[start : start + 400]
    assert "assessment.actionable" in body


def test_the_server_layers_derive_it_too() -> None:
    """The same defect existed in three files; all must be derived now."""
    source = _text(ROOT / "collector/src/server/web.rs")
    assert "wam_actionable > 0" in source
    assert "assessments.iter().any(|a| a.actionable)" in source
    # Only error placeholders (empty assessments nearby) may keep the literal.
    lines = source.splitlines()
    hard = []
    for index, line in enumerate(lines):
        if '"live_actionable": false' not in line:
            continue
        context = "\n".join(lines[max(0, index - 8) : index + 1])
        if '"assessments": []' not in context:
            hard.append(index + 1)
    assert not hard, f"non-placeholder hardcoded sites remain: {hard[:3]}"


def test_a_test_covers_all_three_cases() -> None:
    source = _text(RUNTIME)
    start = source.index("fn live_actionable_reflects_the_snapshot")
    body = source[start : start + 1200]
    assert "no assessments means no actionable" in body or "no actionable finding" in body
    assert "non-actionable" in body
    assert "actionable assessment must set" in body or "must set the field" in body


def test_the_capability_record_that_was_missed() -> None:
    """The fact that reframed the whole WAM investigation."""
    caps = json.loads(_text(CAPS))
    record = json.dumps(caps["research_plane_wam_cers"], ensure_ascii=False)
    assert "R1 actionable" in record
    assert "g4_live_capture" in record
