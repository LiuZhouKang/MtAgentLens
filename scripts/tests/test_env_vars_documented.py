# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Every environment variable the operations doc names must exist in the code.

`docs/architecture.md` gained an "运维环境变量" section listing the variables a deployment has
to know — the collector reads 92, most of them internal tuning. A table of names is only
useful if the names are real: a renamed variable would leave operators setting something the
binary ignores, and nothing would say so.

`MTAGENTLENS_RAW_EVENT_LOG` is the case that prompted this. It was added in ADR-0249 as a
diagnostic tee and documented only inside an ADR, so an operator debugging "did the probe emit
this?" had no way to find it.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ARCH = ROOT / "docs/architecture.md"
SRC = ROOT / "collector/src"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def _documented_names() -> set[str]:
    """Names in the operations table, i.e. `MTAGENTLENS_*`/`MTL_*` inside that section."""
    text = _text(ARCH)
    start = text.index("### 运维环境变量")
    # The section ends at the next heading of the same or higher level.
    rest = text[start + 1 :]
    end = re.search(r"\n#{2,3} ", rest)
    section = rest[: end.start()] if end else rest
    return set(re.findall(r"\b(MTAGENTLENS_[A-Z0-9_]+|MTL_[A-Z0-9_]+)\b", section))


def _code_names() -> set[str]:
    names: set[str] = set()
    for path in SRC.rglob("*.rs"):
        names.update(
            re.findall(
                r'"(MTAGENTLENS_[A-Z0-9_]+|MTL_[A-Z0-9_]+)"',
                path.read_text(encoding="utf-8", errors="replace"),
            )
        )
    return names


def test_the_documented_names_exist_in_the_code() -> None:
    documented = _documented_names()
    code = _code_names()
    assert documented, "the operations section must name at least one variable"
    unknown = sorted(documented - code)
    assert not unknown, f"documented but never read by the collector: {unknown}"


def test_the_diagnostic_tee_is_documented() -> None:
    assert "MTAGENTLENS_RAW_EVENT_LOG" in _documented_names()


def test_the_section_explains_the_diagnostic_cost() -> None:
    text = _text(ARCH)
    assert "150 万行" in text or "万行" in text
