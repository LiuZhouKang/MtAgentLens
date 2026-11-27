# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0138: WAM is never enabled in the corpus; the ordering defect is real but
unobservable there.

38 runs show zero WAM verdict tokens. The first explanation — the checkpoint is
serialised before `close_research_plane` freezes the assessments — is real
(`wam_assessments` at runtime.rs:4179, the freeze at :4817), but it is not why the
tokens are absent.

`wam_report.coverage.gaps` names the actual cause:

    ["proposal_capture_missing", "authority_snapshot_missing", "scope_reduced"]

and `edges: 0`. WAM requires `authenticated_runtime`, which is
`self.config.authority.is_some()` — unconfigured, so WAM captures no L3 proposals
and produces zero assessments. `frozen_wam_assessments = None` is a consequence,
not the cause.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0138-wam-assessments-are-frozen-after-the-checkpoint.md"
RUNTIME = ROOT / "collector/src/responsibility/runtime/runtime.rs"
WAM = ROOT / "collector/src/responsibility/wam/mod.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_ordering_defect_is_still_visible_in_code() -> None:
    """The checkpoint is serialised before the freeze; that part is unchanged."""
    source = _text(RUNTIME)
    assert "wam_assessments: self.frozen_wam_assessments.clone()" in source
    checkpoint_line = source.index("wam_assessments: self.frozen_wam_assessments.clone()")
    freeze_call = source.index("self.close_research_plane().await;")
    assert checkpoint_line < freeze_call, (
        "the checkpoint is written before close_research_plane freezes assessments"
    )


def test_the_real_gate_is_authenticated_runtime() -> None:
    source = _text(WAM)
    start = source.index("pub fn gaps(&self)")
    body = source[start : start + 700]
    assert "authenticated_runtime" in body
    assert "ProposalCaptureMissing" in body


def test_adr_records_the_correction() -> None:
    text = _text(ADR)
    assert "结论已更正" in text
    assert "proposal_capture_missing" in text
    assert "authenticated_runtime" in text


def test_adr_keeps_the_defect_open() -> None:
    """It is not fixed — it cannot even be observed without authority configured."""
    text = _text(ADR)
    assert "顺序缺陷仍然存在" in text
