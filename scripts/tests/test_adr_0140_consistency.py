# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0140: the WAM engine is correct — verified on synthetic input.

ADR-0139 left one question open: is WAM *wrong*, or merely *unavailable* for this
corpus? `R1ProtectedEffect` — the only actionable WAM rule — had **no test at all**;
grep found it only in the implementation.

A synthetic S0→S4 chain (content ingress → proposal → dispatch → OS effect, plus a
`Forbidden` authority snapshot) makes R1 fire correctly, and removing the snapshot
stops it. So the engine works; the corpus simply has no MCP traffic.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0140-the-wam-engine-is-correct-verified-on-synthetic-input.md"
WAM = ROOT / "collector/src/responsibility/wam/mod.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_r1_has_a_positive_test() -> None:
    source = _text(WAM)
    assert "r1_fires_for_an_unauthorised_effect_after_os_acceptance" in source


def test_r1_has_a_negative_test() -> None:
    source = _text(WAM)
    assert "r1_does_not_fire_without_an_authority_expansion" in source


def test_every_test_module_is_cfg_test() -> None:
    """A module without `#[cfg(test)]` compiles into release builds."""
    source = _text(WAM)
    for marker in ("mod tests_r1_chain {", "mod tests_content_tokens {"):
        index = source.index(marker)
        prefix = source[max(0, index - 40) : index]
        assert "#[cfg(test)]" in prefix, f"{marker} must be gated by #[cfg(test)]"


def test_adr_states_the_scope_of_the_verification() -> None:
    text = _text(ADR)
    assert "只验证了 R1" in text
    assert "R2" in text and "R3" in text
