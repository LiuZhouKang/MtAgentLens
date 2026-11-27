# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR numbers must be unique, apart from two documented historical collisions.

Checking index completeness surfaced that `0123` and `0240` each name two different ADR files.
The `0240` collision was introduced this session: `0240-i-duplicated-an-existing-verifier` was
created without noticing `0240-six-paper-claims-depend-on-unshipped-artifacts` already held the
number. Renumbering is unsafe because `ADR-0240` is referenced in 7+ places, and one reference
(in ADR-0239) is ambiguous between the two files.

So the collision is documented and allowlisted, and this gate fails on any *new* duplicate.
"""

from __future__ import annotations

import glob
import os
import re
from collections import Counter

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR_DIR = ROOT / "docs" / "adr"

# The two historical collisions (0123, 0240) were resolved by renumbering the orphan files to
# 0305 and 0304 (ADR-0303). No duplicates remain; any new one fails.
KNOWN_DUPLICATES: set[str] = set()


def _number_prefixes() -> Counter:
    names = [os.path.basename(path)[:4] for path in glob.glob(str(ADR_DIR / "0*.md"))]
    return Counter(names)


def test_adr_numbers_are_unique_except_known() -> None:
    counts = _number_prefixes()
    duplicates = {number for number, count in counts.items() if count > 1}
    unexpected = duplicates - KNOWN_DUPLICATES
    assert not unexpected, f"new duplicate ADR numbers: {sorted(unexpected)}"
    # The allowlist must not silently grow stale.
    assert duplicates == KNOWN_DUPLICATES, (
        f"known-duplicate allowlist is stale: actual={sorted(duplicates)}, "
        f"allowed={sorted(KNOWN_DUPLICATES)}"
    )


def test_every_adr_file_has_an_index_row() -> None:
    """The index must list every ADR file, including the two shared-number ones."""
    names = {os.path.basename(path)[:4] for path in glob.glob(str(ADR_DIR / "0*.md"))}
    index = (ADR_DIR / "README.md").read_text(encoding="utf-8")
    indexed = set(re.findall(r"^\| \[(\d{4})\]", index, re.MULTILINE))
    missing = sorted(names - indexed)
    assert not missing, f"ADR files with no index row: {missing}"


def test_no_duplicate_index_rows() -> None:
    """The index must list each ADR number once (0146/0150 were duplicated — ADR-0303)."""
    index = (ADR_DIR / "README.md").read_text(encoding="utf-8")
    numbers = re.findall(r"^\| \[(\d{4})\]", index, re.MULTILINE)
    counts = Counter(numbers)
    duplicates = sorted(number for number, count in counts.items() if count > 1)
    assert not duplicates, f"ADRs listed more than once in the index: {duplicates}"
