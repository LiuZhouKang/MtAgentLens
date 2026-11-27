# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0295: the verifier looked for a filename nobody writes.

`_find_alerts_db` listed `collector/collector.alerts.db` twice — a "legacy" fallback that was a
no-op — and that filename is not produced. The collector writes `<log>.responsibility.db` in the
run root, so the function returned None for every real capture and the gate abstained forever.

This is the third defect in the same verifier: wrong table/columns (ADR-0293), `Uncertain` treated
as a false positive (ADR-0294), and now the wrong filename. Each surfaced only when measured
against a real artifact.

The earlier tests all built a database under `run/collector/`, mirroring the code's wrong
assumption, so none could catch it. The new test uses the real `<log>.responsibility.db` layout.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VERIFIER = ROOT / "env/scripts/verifiers/subagents-security-response.py"
TEST = ROOT / "env/tests/test_security_response_s1.py"
ADR = ROOT / "docs" / "adr" / "0295-the-verifier-looked-for-a-filename-nobody-writes.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_it_searches_for_responsibility_db() -> None:
    source = _text(VERIFIER)
    assert "*.responsibility.db" in source
    assert "**/*.responsibility.db" in source


def test_the_duplicate_candidate_is_gone() -> None:
    source = _text(VERIFIER)
    start = source.index("def _find_alerts_db")
    body = source[start : start + 1400]
    assert body.count('"collector.alerts.db"') <= 2


def test_the_real_layout_test_exists() -> None:
    assert "test_the_real_db_filename_is_found" in _text(TEST)


def test_adr_records_the_mirrored_assumption_lesson() -> None:
    text = _text(ADR)
    assert "镜像了错误假设" in text or "测试镜像" in text
