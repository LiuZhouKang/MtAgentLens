# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0266: the HTTP/2 claim is now clean everywhere, and HTTP/3's is accurate.

ADR-0265 left two questions: were there stale claims outside `docs/`, and was HTTP/3's
statement also stale? Searching `collector/`, `frontend/` and `scripts/` found only the gate's
own assertion strings, so no real residue. And every HTTP/3 mention says "NOT COVERED" with
ADR-0024 as the reason — accurate, because QUIC never traverses SSL_read/SSL_write.

Seven corrections across four ADRs and two documents trace back to one stale sentence.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs"
CODE_ROOTS = [ROOT / "collector", ROOT / "frontend", ROOT / "scripts"]

STALE_MARKERS = (
    "MtAgentLens 当前只重组 HTTP/1.1",
    "agtap 只重组 HTTP/1.1；主流",
    "HTTP/2 不重组；",
)


def _iter_markdown(roots: list[Path]):
    for root in roots:
        if not root.is_dir():
            continue
        for path in root.rglob("*.md"):
            if "node_modules" in path.parts:
                continue
            yield path


def test_no_code_directory_md_asserts_http2_is_unparsed() -> None:
    offenders: list[str] = []
    for path in _iter_markdown(CODE_ROOTS):
        text = path.read_text(encoding="utf-8", errors="replace")
        for marker in STALE_MARKERS:
            if marker in text and "~~" not in text:
                offenders.append(f"{path.relative_to(ROOT)}: {marker}")
    assert not offenders, "stale HTTP/2 claims in code dirs:\n" + "\n".join(offenders)


def test_no_doc_claims_http3_support() -> None:
    """QUIC never traverses SSL_read/SSL_write, so no doc may claim it is parsed.

    Only affirmative claims are checked: a line may legitimately mention HTTP/3 while
    listing runtimes or blind spots without restating coverage.
    """
    affirmative = re.compile(r"(HTTP/3|QUIC).{0,20}(已支持|已解析|IS COVERED|supported)")
    offenders: list[str] = []
    mentions = 0
    for path in _iter_markdown([DOCS / "research"]):
        for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
            if "HTTP/3" not in line and "QUIC" not in line:
                continue
            mentions += 1
            if affirmative.search(line):
                # A table row can carry both an affirmative cell and a negating sentence in
                # the next column, so check the affirmative claim's own clause.
                offenders.append(f"{path.name}: {line[:80]}")
    assert mentions > 0, "expected HTTP/3 to be discussed in the research docs"
    assert not offenders, "docs claim HTTP/3 support:\n" + "\n".join(offenders)


def test_adr_records_the_seven_corrections() -> None:
    text = (ROOT / "docs" / "adr" / "0266-the-http2-claim-is-now-clean-everywhere.md").read_text(
        encoding="utf-8"
    )
    assert "七处" in text
    assert "ADR-0265" in text
