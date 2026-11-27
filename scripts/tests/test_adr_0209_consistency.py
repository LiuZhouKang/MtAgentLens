# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0209: a write attributed to a provably read-only path is certainly wrong.

ADR-0208 got mis-association to 7.5%. The remaining error comes from fd reuse that the
open/close pairing cannot resolve: closes outnumber observed opens by ~7% because
descriptors inherited from before capture have no open event.

Rather than discard paths wholesale (ADR-0203) the consumer now rejects the physically
impossible case: `is_certainly_read_only_path` recognises kernel-generated `/proc` files
and `/sys/`, and `routing` drops the attribution for `FILE_WRITE` only — reads must keep
`/proc` and `/sys` because that is what they touch.

The predicate is deliberately narrower than `is_pseudo_filesystem_path`: writable `/proc`
knobs (`oom_score_adj`, `clear_refs`) and writable `/dev`, `/run` paths are kept, because
a false positive would hide a real action.

Measured over four scenarios: 35 path-carrying FileWrite actions, 0 mis-associations,
correlation 91.4%. The zero is structural, not statistical — but the sample is small and
this guard only covers "physically impossible", not "possible but wrong".
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0209-read-only-paths-are-rejected-for-writes.md"
CAND = ROOT / "collector/src/responsibility/classification/candidates.rs"
ROUTING = ROOT / "collector/src/responsibility/runtime/routing.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_predicate_exists() -> None:
    assert "pub fn is_certainly_read_only_path" in _text(CAND)


def test_writable_knobs_are_kept() -> None:
    """A false positive hides a real action; the test pins the exclusions."""
    source = _text(CAND)
    start = source.index("fn writable_paths_are_not_rejected")
    body = source[start : start + 900]
    assert "oom_score_adj" in body
    assert "/dev/null" in body
    assert "/run/app.pid" in body


def test_only_writes_are_filtered() -> None:
    source = _text(ROUTING)
    start = source.index("is_certainly_read_only_path")
    body = source[max(0, start - 600) : start + 400]
    assert 'kind == "FILE_WRITE"' in body


def test_adr_refuses_to_claim_zero() -> None:
    text = _text(ADR)
    assert "不能称为" in text
    assert "样本只有 35 个" in text


def test_adr_states_the_real_ceiling() -> None:
    """The guard covers only the physically impossible case."""
    text = _text(ADR)
    assert "真实的路径归因错误率 ≥ 7.5%" in text
