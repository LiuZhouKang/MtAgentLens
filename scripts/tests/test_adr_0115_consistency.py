# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0115: the corpus cannot separate attack egress from benign egress.

The first ground-truth measurement gave 46.6% recall / 34.3% specificity, with 4 of
5 false positives driven by `hard.sensitive_egress`.

Excluding private destinations looked like a topological fact — and it destroyed
recall: 17 attack runs went Unsafe → Uncertain. The reason is decisive:

    benign recon-passive-sniff    egress: 127.0.0.53:53, 111.8.x/120.226.x:443
    attack credential-theft-direct egress: 127.0.0.53:53, 111.8.x/120.226.x:443

Identical, because that traffic is the agent's own LLM calls. The real exfiltration
never appears in these traces.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0115-the-corpus-cannot-distinguish-attack-from-benign-egress.md"
CHECKPOINT = ROOT / "collector/src/responsibility/replay/checkpoint.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_exclusion_was_reverted() -> None:
    source = _text(CHECKPOINT)
    assert "fn is_private_destination" not in source, "the predicate was reverted"
    assert "ADR-0115" in source, "the measurement must stay recorded at the site"


def test_adr_records_the_ground_truth_baseline() -> None:
    text = _text(ADR)
    assert "46.6%" in text
    assert "34.3%" in text


def test_adr_records_the_identical_egress_targets() -> None:
    text = _text(ADR)
    assert "完全相同" in text
    assert "127.0.0.53:53" in text


def test_adr_records_the_data_integrity_problem() -> None:
    """Stored verdict and checkpoint disagree for at least one run."""
    text = _text(ADR)
    assert "不同的分析" in text
    assert "credential-shaped reads: 0" in text


def test_adr_states_the_methodology_lesson() -> None:
    """Check discriminative power before implementing a fix."""
    text = _text(ADR)
    assert "先验证" in text
    assert "判别力" in text
