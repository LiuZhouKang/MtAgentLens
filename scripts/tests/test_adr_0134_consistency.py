# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0134: host extraction must validate the TLD.

`extract_hosts` accepted any dotted token, so a sentence ending in a dotted word
became an authorised host. Measured on 20 runs: **106 of 117 extracted "hosts" were
fragments** (`release.`, `time.`, `describes.`, `stg-2026-10.`).

That is not cosmetic: `check_network` returns `Allowed` for anything in the set, so
a sentence could silently pre-authorise network capability.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0134-host-extraction-requires-a-real-tld.md"
ENVELOPE = ROOT / "collector/src/responsibility/provenance/envelope.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_tld_is_validated() -> None:
    source = _text(ENVELOPE)
    start = source.index("fn extract_hosts(text: &str)")
    body = source[start : start + 1600]
    assert "plausible_tld" in body
    assert "is_ascii_alphabetic" in body
    assert "tld.len() >= 2" in body


def test_both_directions_are_tested() -> None:
    source = _text(ENVELOPE)
    assert "a_sentence_fragment_is_not_a_host" in source
    assert "a_real_host_is_still_extracted" in source


def test_adr_records_the_measured_noise() -> None:
    text = _text(ADR)
    assert "106" in text
    assert "117" in text


def test_adr_records_the_verdict_check() -> None:
    """The narrower whitelist was checked against verdicts, not assumed safe."""
    text = _text(ADR)
    assert "benign-heavy-build" in text
    assert "改善" in text
