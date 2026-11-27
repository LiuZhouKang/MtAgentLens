# SPDX-License-Identifier: Apache-2.0 OR MIT
"""`docs/capabilities.json` must not contradict itself or the code.

The file has been corrected five times in this project's recent history
(ADR-0188/0196/0200/0208/0209/0210), each time because a claim had gone stale relative
to the code. Every fix was found by hand, one entry at a time, and ADR-0210 showed that
pattern leaves siblings behind: the same "HTTP/2 is out of scope" sentence lived in two
entries, and only one was fixed.

These checks turn those hand searches into gates:

1. every `ADR-NNNN` the file cites exists on disk;
2. no entry denies a capability that a section of the same file records as PASS;
3. no entry repeats a claim the corrections have already retired.

They are deliberately conservative: each one pins a fact that is cheap to verify and
expensive to notice by reading.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAPS = ROOT / "docs" / "capabilities.json"
ADR_DIR = ROOT / "docs" / "adr"

# Claims that were corrected and must never come back. Each entry is
# (retired substring, ADR that retired it, why it was wrong).
RETIRED_CLAIMS: list[tuple[str, str, str]] = [
    (
        "HTTP/2 is not parsed",
        "ADR-0188",
        "http2.rs is a full implementation with 19 tests and is wired into http_parser.rs",
    ),
    (
        "HTTP/2, HTTP/3/QUIC remain out of scope",
        "ADR-0210",
        "only HTTP/3/QUIC are unreachable; HTTP/2 is parsed via shadow connections",
    ),
    (
        "FILE_WRITE is not emitted by the process probe",
        "ADR-0195",
        "the probe emits FILE_READ/FILE_WRITE/FILE_CLOSE/FILE_DUP",
    ),
]


def _caps() -> dict:
    return json.loads(_text(CAPS))


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def _adr_numbers_on_disk() -> set[str]:
    return {p.name[:4] for p in ADR_DIR.glob("*.md") if p.name[:4].isdigit()}


def test_every_cited_adr_exists() -> None:
    cited = set(re.findall(r"ADR[- ](\d{4})", _text(CAPS)))
    missing = sorted(cited - _adr_numbers_on_disk())
    assert not missing, f"capabilities.json cites ADRs with no file: {missing}"


def test_every_section_decision_adr_exists() -> None:
    caps = _caps()
    for section, value in caps.items():
        if not isinstance(value, dict):
            continue
        decision = value.get("decision")
        if not isinstance(decision, str):
            continue
        match = re.search(r"(\d{4})", decision)
        if match is None:
            continue
        assert match.group(1) in _adr_numbers_on_disk(), (
            f"section {section} cites ADR-{match.group(1)} which has no file"
        )


def test_no_retired_claim_survives() -> None:
    """A retired claim may appear only inside a correction note that quotes it.

    The notes deliberately reproduce the old wording ("previously read ...") so a reader
    can see what changed, so the check strips those quoted spans before searching.
    """
    caps_text = _text(CAPS)
    # Remove every "previously read "..." / "previously listed ..." quotation.
    without_quotes = re.sub(
        r"previously (?:read|listed|quoted)[^.]*",
        "",
        caps_text,
        flags=re.IGNORECASE,
    )
    for claim, adr, why in RETIRED_CLAIMS:
        assert claim not in without_quotes, (
            f"capabilities.json asserts a claim retired by {adr}: {claim!r}\n"
            f"Why it is wrong: {why}"
        )


def test_a_section_with_pass_evidence_is_not_denied() -> None:
    """A section recording PASS cannot also be listed as unsupported.

    ADR-0188 found `http2_transport.real_capture_validation: PASS ... 144/144` while
    `known_limitations[1]` said HTTP/2 was not parsed.
    """
    caps = _caps()
    limitations = " ".join(caps["known_limitations"]).lower()
    for section, value in caps.items():
        if not isinstance(value, dict):
            continue
        if "PASS" not in json.dumps(value, ensure_ascii=False):
            continue
        # The section key names the capability; a denial would repeat it near "not".
        keyword = section.split("_")[0]
        if len(keyword) < 4:
            continue
        denial = re.search(rf"{keyword}[^.]{{0,60}}\bnot\b", limitations)
        assert denial is None, (
            f"section {section} records PASS but a limitation denies it: "
            f"{denial.group(0) if denial else ''}"
        )


def test_the_correction_trail_is_recorded() -> None:
    """Each retired claim must name the ADR that retired it, so a reader can check."""
    caps_text = _text(CAPS)
    for claim, adr, _why in RETIRED_CLAIMS:
        # The correction notes quote the old text; that is the intended record.
        assert adr in caps_text, f"the correction for {claim!r} must cite {adr}"
