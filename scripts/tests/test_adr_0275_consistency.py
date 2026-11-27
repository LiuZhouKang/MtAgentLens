# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0275: the EXEC fix does not change verdicts, but that is argued statically.

ADR-0273 removed a duplicate `ProcessExec` per EXEC. If that changed verdicts, every detection
number measured before the fix would be incomparable.

Static analysis says it does not: `ProcessExec` appears in `claims/` and `final_decision.rs`
only in tests, its `classify_operation` mapping is a category not a score, and the action count
feeds only the diagnostic `sizes` block. The command-line rules do iterate actions, but the
duplicate row carried a bare `comm` and the rules need arguments to fire.

Measured on one scenario before and after: both produced no alerts. That is weak evidence — a
zero-alert scenario cannot distinguish "same verdict" from "both missed".
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BUFFER = ROOT / "collector/src/responsibility/runtime/buffer.rs"
ADR = ROOT / "docs" / "adr" / "0275-the-exec-fix-does-not-change-verdicts.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_action_count_is_diagnostic_only() -> None:
    source = _text(BUFFER)
    assert '"actions": self.actions.len(),' in source
    # The block it belongs to is the diagnostic "sizes" object.
    start = source.index('"sizes": {')
    assert source.index('"actions": self.actions.len(),') > start


def test_adr_states_the_conclusion_is_static() -> None:
    text = _text(ADR)
    assert "修复不改变判决的理由是静态的" in text
    assert "未验证" in text


def test_adr_admits_the_weak_evidence() -> None:
    text = _text(ADR)
    assert "零告警场景下" in text
    assert "没有信息量" in text
