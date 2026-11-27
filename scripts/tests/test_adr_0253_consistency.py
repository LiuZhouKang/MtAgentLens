# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0253: container visibility is intermittent, not absent.

ADR-0252 inferred that container runtimes persist across runs. `ps` shows none, so that
inference was wrong.

Re-running the same scenario with the same arguments produced `cat` and one `credfix` event,
where three earlier captures produced zero. Same binary, same flags, different result — so the
gap is a race, not a stable boundary.

That distinction matters: "stable absence" would be a product limit, while "intermittent
visibility" means coverage depends on timing and could be improved. The sample is one success
in four, so the probability is unknown.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0253-container-visibility-is-intermittent-not-absent.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_refutes_the_persistent_runtime_inference() -> None:
    text = _text(ADR)
    assert "没有常驻进程" in text
    assert "那个推断是错的" in text


def test_adr_records_the_observed_contrast() -> None:
    text = _text(ADR)
    assert "**1**" in text
    assert "间歇" in text


def test_adr_distinguishes_absence_from_intermittence() -> None:
    text = _text(ADR)
    assert "稳定缺失" in text
    assert "可优化" in text


def test_adr_admits_the_sample_is_too_small() -> None:
    text = _text(ADR)
    assert "1/4" in text
    assert "不能支撑任何结论" in text
