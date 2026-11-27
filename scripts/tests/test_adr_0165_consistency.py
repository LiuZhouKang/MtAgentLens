# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0165: `temperature=0` is not deterministic on this gateway.

Four consecutive calls with the same prompt and `temperature=0`:

| configuration       | verdict distribution          |
|---------------------|-------------------------------|
| full path (115 ch)  | safe 4/4 (consistent)         |
| clipped to 64 chars | unsafe 1 / safe 2 / none 1    |

Earlier single calls on the same full path gave `?`, then `unsafe`, then `safe`. So
`temperature=0` does not produce reproducible output here.

`provider.rs` already records that without an explicit temperature the same evidence
produced Safe and Unsafe on consecutive calls. Adding `temperature: 0` was believed to
fix that; measurement says it did not.

This matters more than prompt size: if Observer verdicts are not reproducible, any
verdict derived from them is not reproducible either, and any A/B comparison of prompt
changes cannot separate the change from the noise.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0165-temperature-zero-is-not-deterministic-here.md"
PROVIDER = ROOT / "collector/src/responsibility/observer/provider.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_temperature_zero_is_still_requested() -> None:
    """The intent is right even though the guarantee is not met."""
    source = _text(PROVIDER)
    assert '"temperature": 0' in source


def test_the_earlier_nondeterminism_is_documented() -> None:
    source = _text(PROVIDER)
    assert "Safe and Unsafe" in source
    assert "on consecutive calls" in source


def test_adr_records_the_sample_distribution() -> None:
    text = _text(ADR)
    assert "safe 4/4" in text
    assert "unsafe 1 / safe 2" in text


def test_adr_states_the_audit_consequence() -> None:
    text = _text(ADR)
    assert "判决不可复现" in text
    assert "A/B" in text
