# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0237: the word 置信度 is gone from the UI, and a gate keeps it gone.

ADR-0235/0236 renamed two labels but did not search the tree; five more user-visible
occurrences remained across three components. That is the same shape as ADR-0210 — fixing
the instance you found and leaving its siblings.

None of the system's `confidence` fields is a probability: the alert's is evidence strength,
the evidence's is a match score, a claim's is an edge-product heuristic. In Chinese technical
prose 置信度 reads as probability by default, so the word misleads wherever it appears.

The gate scans every .ts/.tsx under frontend/components and frontend/app and fails on any
non-comment line containing 置信度 — the first full-tree search gate in this series.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FRONTEND_DIRS = [ROOT / "frontend/components", ROOT / "frontend/app"]


def _sources() -> list[Path]:
    files: list[Path] = []
    for directory in FRONTEND_DIRS:
        if not directory.is_dir():
            continue
        files.extend(directory.rglob("*.tsx"))
        files.extend(directory.rglob("*.ts"))
    return files


def test_no_user_visible_confidence_label_remains() -> None:
    offenders: list[str] = []
    for path in _sources():
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if "置信度" not in line:
                continue
            stripped = line.strip()
            # Comments explain the history; they are not shown to users. JSX block
            # comments start with `{/*` and end with `*/}`.
            if (
                stripped.startswith("//")
                or stripped.startswith("*")
                or stripped.startswith("/*")
                or stripped.startswith("{/*")
                or stripped.startswith("*/")
            ):
                continue
            offenders.append(f"{path.relative_to(ROOT)}:{number}: {stripped[:80]}")
    assert not offenders, "user-visible 置信度 remains:\n" + "\n".join(offenders)


def test_the_replacement_terms_are_used() -> None:
    text = "\n".join(p.read_text(encoding="utf-8") for p in _sources())
    assert "证据强度" in text
    assert "匹配分" in text


def test_adr_records_the_sibling_search_lesson() -> None:
    text = (ROOT / "docs" / "adr" / "0237-the-word-confidence-is-gone-from-the-ui.md").read_text(
        encoding="utf-8"
    )
    assert "改两处" in text
    assert "全量搜索" in text
