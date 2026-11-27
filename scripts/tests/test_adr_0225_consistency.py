# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0225: container-internal coverage is recorded as absent.

`capabilities.json` had 33 limitations and none mentioned containers, namespaces, podman or
docker — even though the MASleuth scenarios run containerised (`pasta` appears in the
process tree). That is a product boundary with no record.

The measured facts: capture works on host pids; one `run_shell` calling `cat` produced zero
actions and `cat` never appeared in `process_events`, while the container runtime pid did;
and non-containerised host capture is unaffected (20 `cat` runs, 480 events, complete
chains).

Three explanations were proposed and refuted in turn (ADR-0218 self-heal deadlock, ADR-0219
invisibility, ADR-0224 short-lived mis-pairing). The cause is unknown and this environment
cannot run containers to settle it, so the limitation records the gap instead of a guess.
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs" / "capabilities.json"
ADR = ROOT / "docs" / "adr" / "0225-container-internal-coverage-is-recorded-as-absent.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_gap_is_recorded() -> None:
    """The entry was rewritten in ADR-0252: the cause is now measured as start order."""
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][33]
    assert "depends on probe start order" in entry
    assert "not a container boundary" in entry


def test_the_entry_names_the_mechanism_and_the_rejected_fixes() -> None:
    caps = json.loads(_text(CAPS))
    entry = caps["known_limitations"][33]
    assert "ADR-0251" in entry
    assert "+39%" in entry


def test_adr_admits_it_does_not_solve_the_problem() -> None:
    text = _text(ADR)
    assert "只是记录了未知" in text
    assert "三次修正自己的归因" in text


def test_adr_flags_the_systematic_bias() -> None:
    text = _text(ADR)
    assert "系统性偏差" in text
