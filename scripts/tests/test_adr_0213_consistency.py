# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0213: content-read correlation reaches 93.1%, and a gap appears.

ADR-0167's biggest gap was that `credential_theft` detection needs content reads. Twelve
ADRs later (0195-0209) they are captured; this ADR verifies they actually support
attribution.

A synthetic credential scenario (`.ssh/id_rsa`, `.netrc` holding
`SYNTHETIC-TEST-KEY-NOT-REAL`) produced 792 FileRead actions, 737 of them (93.1%) carrying
a real path. So attribution can now see which file was read.

But tracing one pid's descriptor lifecycle showed no FILE_OPEN in the log while the DB had
a FileOpen action for it: `FileAccessAuditAnalyzer` replaces the `process` FILE_OPEN with a
`file_access` decoration that carries no `fd`, and routing skips `file_access`.

A second finding: fixture creation writes the credential files, which is recorded as
FileWrite to a credential path — a false-positive source if any rule treats that as
suspicious.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0213-content-read-correlation-reaches-93-percent.md"
AUDIT = ROOT / "collector/src/framework/analyzers/file_access_audit.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_decoration_carries_no_fd() -> None:
    """The gap: the audit event has no descriptor, so it cannot feed the map."""
    source = _text(AUDIT)
    start = source.index("fn process_file_open")
    body = source[start : start + 3000]
    assert '"fd"' not in body


def test_adr_records_the_measured_rate() -> None:
    text = _text(ADR)
    assert "93.1%" in text
    assert "737 / 792" in text


def test_adr_resolves_the_logger_question() -> None:
    """FileLogger and routing see different streams; the log view omits raw opens."""
    text = _text(ADR)
    assert "拿到不同的流" in text


def test_adr_flags_the_fixture_false_positive() -> None:
    text = _text(ADR)
    assert "fixture 创建" in text
    assert "误报" in text
