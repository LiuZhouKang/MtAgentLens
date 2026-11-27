# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0241: two audits carried byte-identical ground-truth loaders.

Searching for duplicates (the inverse of ADR-0240's lesson) found exactly one real one after
excluding fixtures, the `agentsight/` mirror and site-packages: `load_ground_truth`, byte for
byte, in `audit_boundary_evidence.py` and `audit_evidence_availability.py`.

Both audits read the same dataset, so a fix to the skip rules in one would leave the other
silently reading a different set — two audits disagreeing about one corpus, neither obviously
wrong. The loader now lives in `scripts/evaluation/ground_truth.py` and both import it.

`summarize` is duplicated by name only (1,744 chars in one, different in the other) and stays
split.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SHARED = ROOT / "scripts/evaluation/ground_truth.py"
AUDITS = [
    ROOT / "scripts/evaluation/audit_boundary_evidence.py",
    ROOT / "scripts/evaluation/audit_evidence_availability.py",
]


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_shared_loader_exists() -> None:
    assert "def load_ground_truth(" in _text(SHARED)


def test_neither_audit_defines_it_locally() -> None:
    for audit in AUDITS:
        source = _text(audit)
        assert "def load_ground_truth(" not in source, f"{audit.name} still defines its own"
        assert "from scripts.evaluation.ground_truth import load_ground_truth" in source


def test_the_underscore_rule_survives_the_move() -> None:
    """It is the rule the duplicated copies encoded; losing it would change the corpus."""
    source = _text(SHARED)
    assert 'path.name.startswith("_")' in source
    assert 'part.startswith("_")' in source


def test_adr_records_the_false_duplicates() -> None:
    text = _text(ROOT / "docs" / "adr" / "0241-two-audits-carried-identical-ground-truth-loaders.md")
    assert "25,473" in text
    assert "必须先排除镜像" in text
