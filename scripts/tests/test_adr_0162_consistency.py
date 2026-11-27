# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0162: switching models is not the fix — prompt size is.

ADR-0157 suggested a faster model; this round tested it by switching
`env/config/observer.toml` to `workbuddy/glm-5.3-flash`. The result was *worse*:
1 of 4 attempts succeeded (25%) versus 50% for `hy4flash-free`.

The real pattern, across both captures:

| prompt_chars   | result                                    |
|----------------|-------------------------------------------|
| 3,149 - 3,838  | all success (13.5-18.2 s)                 |
| 8,680 - 9,026  | mostly timeout, a few success (17.3-20 s) |

Enabling the cohort probe also corrected ADR-0161: candidates reach **16**, not the 6
seen in one capture — so restoring the 64 cap was right, and `candidate_facts` alone
accounts for 4,787 chars at 16 candidates, over half the prompt. The "8,680 is the
floor" claim was wrong.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0162-the-model-is-not-the-bottleneck.md"
HARNESS = ROOT / "scripts/evaluation/g3_live_batch.py"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_prompt_debug_switch_survives_sudo() -> None:
    source = _text(HARNESS)
    assert '"MTL_OBSERVER_PROMPT_DEBUG"' in source


def test_adr_records_the_model_switch_result() -> None:
    text = _text(ADR)
    assert "25%" in text
    assert "glm-5.3-flash" in text


def test_adr_records_the_size_threshold() -> None:
    text = _text(ADR)
    assert "3,149" in text
    assert "8,689" in text


def test_adr_corrects_the_floor_claim() -> None:
    text = _text(ADR)
    assert "4,787" in text
    assert "这个判断错了" in text
