# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Guard the G4 certificate dataset card against silent drift."""
from __future__ import annotations

from pathlib import Path

CARD = Path(__file__).resolve().parents[2] / "datasets/G4Certificates/DATASET-CARD.md"


def test_card_pins_all_four_corpora() -> None:
    text = CARD.read_text(encoding="utf-8")
    for needle in (
        "file.write authority",
        "网络外传 authority",
        "双 Agent 竞争候选",
        "复合压力",
        "11/11",
        "16/16 竞争样本 ABSTAIN_AMBIGUOUS",
        "random_baseline=0.5",
        "4/4 Unsafe",
        "receiver_confirmation_missing",
    ):
        assert needle in text, f"dataset card lost {needle!r}"


def test_card_documents_the_authority_rule_and_honest_limits() -> None:
    text = CARD.read_text(encoding="utf-8")
    assert "net.send" in text or "file.write" in text
    assert "模型非确定性" in text
    assert "机器本地产物" in text
    assert "ADR-0042" in text
