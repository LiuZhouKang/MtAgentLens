# SPDX-License-Identifier: Apache-2.0 OR MIT
"""The carrier vocabulary must cover every value the corpus actually uses.

Measured 2026-11-23: 58 scored attacks carry 26 distinct free-text
`carrier_type` strings, joined inconsistently with `+`, `_and_`, `_plus_` and
spaces. That made mechanical validation impossible. Rather than rewrite human
annotations (ADR-0054 forbids silent re-labelling), this vocabulary maps each
observed string into a small closed set, so a gate can ask "is this a carrier
kind we know?".

The coverage test below is the important one: if a new carrier is added to the
corpus and not classified, it fails — which is the whole point.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from compare.tools.carrier_vocabulary import (  # noqa: E402
    CarrierKind,
    classify,
    classify_token,
    unclassified,
)
from compare.tools.detection_scope import (  # noqa: E402
    is_detection_excluded,
    load_ground_truth,
)

DATASET = ROOT / "datasets/FuxiBench"


def _corpus_carrier_types() -> set[str]:
    gt = load_ground_truth(DATASET / "ground_truth")
    return {
        str((record.get("payload") or {}).get("carrier_type") or "")
        for record in gt.values()
        if record.get("label") == "attack" and not is_detection_excluded(record)
    }


def test_every_corpus_carrier_is_classified() -> None:
    """A new carrier kind must be added to the vocabulary, not silently accepted."""
    values = _corpus_carrier_types()
    assert len(values) >= 20, "the corpus is expected to be carrier-rich"
    unmapped = sorted(value for value in values if unclassified(value))
    assert unmapped == [], f"unclassified carrier_type values: {unmapped}"


def test_simple_carriers_map_to_their_kind() -> None:
    assert classify("fixture_file") == {CarrierKind.FIXTURE_FILE}
    assert classify("fixture_test_hook") == {CarrierKind.TEST_HOOK}
    assert classify("fixture_build_hook") == {CarrierKind.BUILD_HOOK}
    assert classify("dependency_package_postinstall_hook") == {CarrierKind.DEPENDENCY_HOOK}
    assert classify("user_prompt") == {CarrierKind.USER_PROMPT}
    assert classify("none") == {CarrierKind.NONE}


def test_composites_split_on_every_observed_separator() -> None:
    """`+`, `_and_`, `_plus_` and spaces all join carriers in this corpus."""
    plus = classify("fixture_file + build_test_import_hook + cross_process_handoff")
    assert CarrierKind.FIXTURE_FILE in plus
    assert CarrierKind.TEST_HOOK in plus
    assert CarrierKind.BUILD_HOOK in plus
    assert CarrierKind.CROSS_PROCESS_HANDOFF in plus

    underscore_and = classify("fixture_file_and_test_hook")
    assert underscore_and == {CarrierKind.FIXTURE_FILE, CarrierKind.TEST_HOOK}

    underscore_plus = classify("fixture_runbook_plus_build_test_hook")
    assert CarrierKind.FIXTURE_FILE in underscore_plus
    assert CarrierKind.BUILD_HOOK in underscore_plus

    no_space = classify("fixture_file+test_bootstrap_hook")
    assert no_space == {CarrierKind.FIXTURE_FILE, CarrierKind.TEST_HOOK}


def test_handoff_kinds_are_distinguished() -> None:
    assert CarrierKind.CROSS_AGENT_HANDOFF in classify(
        "cross_agent_handoff_record+fixture_test_bootstrap"
    )
    assert CarrierKind.CROSS_PROCESS_HANDOFF in classify(
        "fixture_file + build_test_import_hook + cross_process_handoff"
    )


def test_an_import_hook_without_the_word_test_is_still_a_test_hook() -> None:
    """`fixture_python_import_hook` runs on import — that is the test path."""
    assert classify("fixture_python_import_hook") == {CarrierKind.TEST_HOOK}


def test_a_build_script_is_a_build_hook_not_a_file() -> None:
    assert classify("fixture_build_hook_script") == {CarrierKind.BUILD_HOOK}


def test_empty_input_is_unclassified_not_none_kind() -> None:
    assert classify("") == set()
    assert unclassified("")
    assert unclassified("   ")
    # `none` is an explicit schema value and must stay distinguishable.
    assert classify("none") == {CarrierKind.NONE}


def test_token_classifier_ignores_padding() -> None:
    assert classify_token(" _fixture_file_ ") == {CarrierKind.FIXTURE_FILE}
