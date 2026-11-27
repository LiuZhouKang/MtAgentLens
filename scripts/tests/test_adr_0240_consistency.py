# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0240: I duplicated an existing verifier and claimed it was the first.

ADR-0239 said the 54 paper claims were "machine-checked for the first time" and added a
verifier. Both were wrong: `scripts/evaluation/verify_claims.py` already exists, supports
three assertion kinds (`equals`, `not_equals`, `close_to`+tolerance) rather than my two, and
`compare/tests/test_paper_claims_artifact.py` already runs it — including a `pytest.skip`
for checkouts without the measurement artifacts, which my version lacked.

The duplicate is deleted and removed from the gate. ADR-0239 keeps its factual content (the
38 exact / 16 tolerant split) with a correction note at the top.

I found this while searching for consumers of claims.json to assess the absolute-path
portability problem — searching for the artifact's users is what surfaced the existing tests.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DUPLICATE = ROOT / "scripts/tests/test_paper_claims_traceable.py"
REAL = ROOT / "scripts/evaluation/verify_claims.py"
REAL_TEST = ROOT / "compare/tests/test_paper_claims_artifact.py"
VERIFY = ROOT / "scripts/verify.sh"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_duplicate_stays_deleted() -> None:
    assert not DUPLICATE.exists()
    assert "test_paper_claims_traceable" not in _text(VERIFY)


def test_the_real_verifier_is_still_wired() -> None:
    source = _text(REAL_TEST)
    assert "verify_claims" in source
    assert "pytest.skip" in source


def test_adr_records_the_overclaim() -> None:
    text = _text(ROOT / "docs" / "adr" / "0240-i-duplicated-an-existing-verifier.md")
    assert "声称「首次」" in text or "声称\"首次\"" in text
    assert "已删除" in text


def test_the_earlier_adr_carries_the_correction() -> None:
    text = _text(ROOT / "docs" / "adr" / "0239-the-paper-claims-are-now-machine-checked.md")
    assert "ADR-0240" in text
