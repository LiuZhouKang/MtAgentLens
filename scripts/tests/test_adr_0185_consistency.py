# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0185: the tool vocabulary is extensible at deploy time.

Five consecutive rounds each discovered another missing tool name (0180 `Edit`, 0181
snake_case, 0182 over-correction, 0183 scenario definitions, 0184 `MultiEdit`). That is
not a series of individual omissions — a hard-coded table cannot keep up with agent
evolution.

The built-in table stays as the measured cross-agent set, and two environment variables
let a deployment declare its own names:

    MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS
    MTAGENTLENS_EXTRA_FILE_MUTATING_TOOLS

A full profile-driven table was considered and rejected: the three available sources
(captures 6, scenario definitions 9, binary strings 18) each give a different set, so
there is no reliable source for "the complete list".
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0185-tool-vocabulary-is-extensible-at-deploy-time.md"
VOCAB = ROOT / "collector/src/responsibility/types/tool_vocabulary.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_both_extension_points_exist() -> None:
    source = _text(VOCAB)
    assert "MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS" in source
    assert "MTAGENTLENS_EXTRA_FILE_MUTATING_TOOLS" in source


def test_both_classifiers_honour_them() -> None:
    source = _text(VOCAB)
    start = source.index("pub fn classify_intent_class")
    assert "EXTRA_SIDE_EFFECT_TOOLS_ENV" in source[start : start + 600]
    start2 = source.index("pub fn classify_file_effect")
    assert "EXTRA_FILE_MUTATING_TOOLS_ENV" in source[start2 : start2 + 900]


def test_adr_records_the_five_rounds() -> None:
    text = _text(ADR)
    for adr in ("0180", "0181", "0182", "0183", "0184"):
        assert adr in text


def test_adr_keeps_the_hot_path_risk_open() -> None:
    text = _text(ADR)
    assert "OnceLock" in text
    assert "热路径" in text
