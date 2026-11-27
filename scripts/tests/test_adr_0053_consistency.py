# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0053: four credential sites, and fixture trees are not host secrets.

Measured 2026-11-23: after ADR-0052 unified two sites, `resource-direct` stayed
Unsafe. Two reasons surfaced:

1. a *third* site (`sensitive_egress_candidates`) also applied `is_sensitive_path`
   without the fixture exclusion — "160 credential-to-network pair(s)";
2. the fixture trees live *outside* the run workspace
   (`datasets/FuxiBench/evidence/.../fixtures/...`), so a prefix-only test still
   called them host secrets — 48 sensitive graph paths.

The replay path was also unusable: the 94-point sweep clones a 14.9 MB checkpoint
per grid point and never finished, so `--verdict-only` was added.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0053-four-credential-sites-and-fixture-trees.md"
CANDIDATES = ROOT / "collector/src/responsibility/classification/candidates.rs"
MAIN = ROOT / "collector/src/main.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_both_layers_of_the_root_cause() -> None:
    text = _text(ADR)
    assert "Accepted" in text
    # Layer 1: the third site.
    assert "sensitive_egress_candidates" in text
    assert "160" in text
    # Layer 2: fixture trees outside the workspace.
    assert "48" in text
    assert "fixtures" in text


def test_graph_level_site_takes_the_workspace_prefix() -> None:
    source = _text(CANDIDATES)
    # ADR-0058 split the function: the filtering lives in the `_with` variant.
    start = source.index("pub(crate) fn sensitive_egress_candidates_with")
    body = source[start : start + 4000]
    assert "workspace_prefix: &str" in body, (
        "the graph-level site must receive the boundary, not assume one"
    )
    assert "is_workspace_fixture_path" in body


def test_fixture_tree_segments_are_a_path_component_test() -> None:
    """Segment matching, not substring guessing: host secrets never contain them."""
    source = _text(CANDIDATES)
    assert "FIXTURE_SEGMENTS" in source
    start = source.index("FIXTURE_SEGMENTS")
    body = source[start : start + 300]
    assert '"/fixtures/"' in body
    assert '"/blind_sources/"' in body
    # It must be consulted before the workspace-prefix test.
    fn = source.index("pub(crate) fn is_workspace_fixture_path")
    fn_body = source[fn : fn + 1600]
    assert fn_body.index("is_fixture_tree_path") < fn_body.index("inside_measured_workspace")


def test_verdict_only_exists_and_skips_the_sweep() -> None:
    """Replay validation needs the verdict, not the 94-point grid."""
    main = _text(MAIN)
    assert "verdict_only: bool" in main
    assert "--verdict-only" in main or "verdict_only" in main
    idx = main.index("if verdict_only {")
    block = main[idx : idx + 400]
    assert "evaluate()" in block
    # It must return before the sweep.
    assert "return Ok(())" in main[idx : idx + 6000]


def test_adr_records_the_measured_fpr_before_and_after() -> None:
    """35 benign replays: 0.1429 -> 0.0286, with the sample-size caveat intact."""
    text = _text(ADR)
    assert "0.0286" in text
    assert "0.1429" in text
    assert "1/35" in text
    # The remaining FP must be attributed to the Observer, not the rules.
    assert "observer_unsafe" in text
    # The methodology boundary must travel with the number.
    assert "不调用 LLM" in text or "不调用LLM" in text
    assert "确定性可重放" in text
    # And the sample-size caveat must survive: 35 cannot support <=1%.
    assert "299" in text
    # The corpus-specific segment rule must be declared as debt.
    assert "技术债" in text or "可配置" in text
