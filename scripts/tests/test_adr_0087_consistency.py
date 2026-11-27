# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0087: human review refuted the 81.6% — it was `/proc` all along.

Three ADRs recorded "we proved the root became concrete, never that it is
correct". This round did the review and found the concrete nodes were
`/proc/version` and `/proc/sys/kernel/ngroups_max` — introspection reads, not
causes. 23.7% of samples were that; after excluding pseudo-filesystems the root
falls back to the agent in 130/131 samples.

The 81.6% was a metric propped up by meaningless nodes. ADR-0085/0086 are
retracted.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADR = ROOT / "docs" / "adr" / "0087-root-cause-samples-show-the-number-was-hollow.md"
ADR_85 = ROOT / "docs" / "adr" / "0085-root-cause-before-after.md"
ADR_86 = ROOT / "docs" / "adr" / "0086-root-cause-holds-on-the-full-corpus.md"
TRACEBACK = ROOT / "collector/src/responsibility/claims/traceback.rs"
MAIN = ROOT / "collector/src/main.rs"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_adr_records_the_measured_uselessness() -> None:
    text = _text(ADR)
    assert "99.3%" in text
    assert "23.7%" in text


def test_adr_records_the_post_fix_collapse() -> None:
    """The decisive number: after excluding /proc, roots fall back to the agent."""
    text = _text(ADR)
    assert "130 / 131" in text
    assert "彻底撤回" in text


def test_the_earlier_adrs_are_marked_retracted() -> None:
    for path in (ADR_85, ADR_86):
        text = _text(path)
        assert "结论已撤回" in text, f"{path} must carry the retraction"
        assert "不得再引用" in text


def test_pseudo_filesystems_are_excluded_from_root_candidates() -> None:
    source = _text(TRACEBACK)
    start = source.index("let deepest_specific")
    body = source[start : start + 1600]
    assert "is_pseudo_filesystem_path" in body
    assert "pseudo_filesystem_nodes_are_not_root_candidates" in source


def test_samples_export_the_root_path_not_just_the_kind() -> None:
    """"Resource" cannot be judged correct; a path can."""
    source = _text(MAIN)
    start = source.index("fn root_cause_samples")
    body = source[start : start + 2200]
    assert '"root_resource"' in body
    assert '"chain"' in body


def test_adr_states_the_export_gap_that_still_blocks_evaluation() -> None:
    """75.6% of empty paths is my exporter's flaw, not a wrong root."""
    text = _text(ADR)
    assert "导出缺陷" in text or "导出不完整" in text
