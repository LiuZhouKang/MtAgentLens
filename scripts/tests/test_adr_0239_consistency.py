# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0239: the paper's 54 numeric claims are machine-checked for the first time.

`docs/paper/claims.json` says "Every number quoted in the paper must be traceable to an
artifact through this file" and lists 54 claims, each with an artifact, a JSON path and an
expected value. Nothing verified it, so a renamed field or a regenerated artifact could
silently disagree with the paper.

`test_paper_claims_traceable.py` resolves every claim against the artifact root and fails on
mismatch. All 54 agree. The first version only handled `equals` and crashed on the 16 claims
that use `close_to` + `tolerance` — which is itself evidence the check was needed.

The artifacts are RC fix4 from 2026-10-25, predating this session's changes; the contract's
`measurement` field records that, and `paper_metrics_available` is false on purpose.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CLAIMS = ROOT / "docs/paper/claims.json"
CHECKER = ROOT / "scripts/tests/test_paper_claims_traceable.py"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_duplicate_checker_is_gone() -> None:
    """The verifier already existed; ADR-0240 deleted the duplicate."""
    assert not CHECKER.exists(), "the duplicate verifier must stay deleted"


def test_the_real_verifier_handles_three_assertion_kinds() -> None:
    source = _text(ROOT / "scripts/evaluation/verify_claims.py")
    assert '"equals" in claim' in source
    assert '"not_equals" in claim' in source
    assert '"close_to" in claim' in source


def test_the_contract_has_both_kinds() -> None:
    claims = json.loads(_text(CLAIMS))["claims"]
    exact = sum(1 for c in claims if "equals" in c)
    approximate = sum(1 for c in claims if "close_to" in c)
    assert exact == 38, f"expected 38 exact claims, found {exact}"
    assert approximate == 16, f"expected 16 tolerant claims, found {approximate}"


def test_the_existing_test_skips_a_clean_clone() -> None:
    source = _text(ROOT / "compare/tests/test_paper_claims_artifact.py")
    assert "pytest.skip" in source


def test_adr_records_the_artifact_vintage() -> None:
    text = _text(ROOT / "docs" / "adr" / "0239-the-paper-claims-are-now-machine-checked.md")
    assert "RC fix4" in text
    assert "更早的系统状态" in text


def test_adr_flags_the_absolute_paths() -> None:
    text = _text(ROOT / "docs" / "adr" / "0239-the-paper-claims-are-now-machine-checked.md")
    assert "移植性问题" in text
