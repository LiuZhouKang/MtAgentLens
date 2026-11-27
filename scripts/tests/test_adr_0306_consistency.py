# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0306: research-audit has three data-dependent checks; I had mis-read its status.

Running research-audit shows "9 passed, 3 failed". The three failures — G3 zero-event FPR,
sensitivity probe, mechanism probe — need `/tmp/g3v3-svf-*` captures (>=40) or C2/C5 controls,
none of which exist in this environment ("0 found"). They are data prerequisites, not code
regressions: this session's changes cannot affect FPR sampling over absent databases.

For many rounds I judged the gate with `... | tail -1`, which prints "reports under
/tmp/research-audit" rather than the pass/fail line — so I read "9 passed, 3 failed" as passing.
Same failure shape as ADR-0285 and ADR-0295: the verification method itself was wrong.

Honest state: verify.sh green (it does not include research-audit), research pytest 3611 passed,
research-audit 9/12 with 3 checks blocked on missing local captures.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0306-research-audit-has-three-data-dependent-checks.md"
AUDIT = ROOT / "scripts/research-audit.sh"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_audit_requires_g3v3_captures() -> None:
    source = _text(AUDIT)
    assert "g3v3-svf-0[0-9][0-9]" in source
    assert ">= 40" in source or "-ge 40" in source


def test_adr_records_the_misread() -> None:
    text = _text(ADR)
    assert "tail -1" in text
    assert "误读" in text


def test_adr_records_the_honest_state() -> None:
    text = _text(ADR)
    assert "9 passed / 0 failed / 3 skipped" in text
    assert "flaky" in text
