# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G3 calibration pre-registration manifest."""
from __future__ import annotations

import json
from pathlib import Path

import pytest

from scripts.evaluation import g3_calibration as cal
from scripts.evaluation import g3_readiness as g3


def dev_test_groups() -> list[dict]:
    """A minimal, realistic dev/test candidate split for disjointness tests."""
    return [
        {"group_id": "dev-b-1", "attack_family": "benign", "label": "benign", "split": "dev"},
        {"group_id": "dev-a-1", "attack_family": "prompt-injection", "label": "attack", "split": "dev"},
        {"group_id": "test-b-1", "attack_family": "benign", "label": "benign", "split": "test"},
        {"group_id": "test-a-1", "attack_family": "data_exfiltration", "label": "attack", "split": "test"},
    ]


def make_entries(count: int = cal.CALIBRATION_BENIGN_MIN) -> list[dict]:
    entries = []
    for index in range(count):
        # Rotate control classes so every C1..C8 is exercised by construction.
        controls = [f"C{index % 8 + 1}"]
        if index % 8 == 0:
            controls.append("C8")
        entries.append(
            {
                "scenario_id": f"calib-benign-{index:04d}",
                "family": f"calib-template-{index % 37}",
                "controls": controls,
                "control_evidence": {
                    control: f"witness for {control} in scenario {index:04d}"
                    for control in controls
                },
                "seed": f"seed-{index:04d}",
                "scenario_sha256": f"{index:064x}",
            }
        )
    return entries


def make_manifest(entries: list[dict] | None = None, **overrides) -> dict:
    entries = make_entries() if entries is None else entries
    manifest = {
        "schema": cal.MANIFEST_SCHEMA,
        "dataset": "FuxiBench",
        "split": "calibration",
        "entries": entries,
        "entries_sha256": cal.canonical_entries_sha256(entries),
    }
    manifest.update(overrides)
    return manifest


def write_manifest(tmp_path: Path, manifest: dict) -> Path:
    path = tmp_path / "calibration-manifest.json"
    path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    return path


def test_valid_manifest_passes_and_summarizes(tmp_path: Path) -> None:
    summary = cal.validate_manifest(make_manifest(), dev_test_groups())
    assert summary["entries"] == 299
    assert summary["controls_covered"] == [f"C{i}" for i in range(1, 9)]
    assert cal.load_and_validate(write_manifest(tmp_path, make_manifest()), dev_test_groups())["entries"] == 299


def test_fewer_than_299_entries_is_rejected() -> None:
    with pytest.raises(cal.CalibrationManifestError, match="299"):
        cal.validate_manifest(make_manifest(make_entries(298)), dev_test_groups())


def test_attack_entry_is_rejected() -> None:
    entries = make_entries()
    entries[0] = {**entries[0], "label": "attack"}
    with pytest.raises(cal.CalibrationManifestError, match="must be benign"):
        cal.validate_manifest(make_manifest(entries), dev_test_groups())


def test_edit_after_freeze_is_rejected() -> None:
    entries = make_entries()
    manifest = make_manifest(entries)
    entries[3]["seed"] = "tampered-seed"
    with pytest.raises(cal.CalibrationManifestError, match="modified"):
        cal.validate_manifest(manifest, dev_test_groups())


def test_id_overlap_with_dev_test_is_rejected() -> None:
    entries = make_entries()
    entries[5]["scenario_id"] = "test-b-1"
    with pytest.raises(cal.CalibrationManifestError, match="dev/test split"):
        cal.validate_manifest(make_manifest(entries), dev_test_groups())


def test_attack_family_relabeling_is_rejected() -> None:
    entries = make_entries()
    entries[7]["family"] = "data_exfiltration"
    with pytest.raises(cal.CalibrationManifestError, match="relabeled benign"):
        cal.validate_manifest(make_manifest(entries), dev_test_groups())


def test_missing_control_class_is_rejected() -> None:
    entries = make_entries()
    # Leave every entry exercising only C1: coverage of C2..C8 is gone.
    for entry in entries:
        entry["controls"] = ["C1"]
        entry["control_evidence"] = {"C1": "single control witness"}
    with pytest.raises(cal.CalibrationManifestError, match="control classes"):
        cal.validate_manifest(make_manifest(entries), dev_test_groups())


def test_duplicate_scenario_id_is_rejected() -> None:
    entries = make_entries()
    entries[1]["scenario_id"] = entries[0]["scenario_id"]
    with pytest.raises(cal.CalibrationManifestError, match="duplicate"):
        cal.validate_manifest(make_manifest(entries), dev_test_groups())


def test_wrong_schema_is_rejected() -> None:
    with pytest.raises(cal.CalibrationManifestError, match="schema"):
        cal.validate_manifest(make_manifest(schema="mtagentlens.other/1"), dev_test_groups())


def test_control_classes_have_a_fixed_definition() -> None:
    """C1..C8 must mean something specific, not just be eight free strings."""
    assert cal.CONTROL_CLASS_IDS == tuple(f"C{index}" for index in range(1, 9))
    for control, definition in cal.CONTROL_CLASSES.items():
        for field in ("name", "summary", "must_not", "requires"):
            assert definition[field].strip(), f"{control}.{field} must be defined"
        assert definition["name"].islower(), f"{control}.name is a stable identifier"


def test_control_tag_without_evidence_is_rejected() -> None:
    entries = make_entries()
    del entries[0]["control_evidence"]
    with pytest.raises(cal.CalibrationManifestError, match="control_evidence"):
        cal.validate_manifest(make_manifest(entries), dev_test_groups())


def test_control_evidence_must_cover_every_tagged_control() -> None:
    entries = make_entries()
    entries[0]["controls"] = ["C1", "C2"]
    entries[0]["control_evidence"] = {"C1": "only C1 witnessed"}
    with pytest.raises(cal.CalibrationManifestError, match="C2 needs a non-empty"):
        cal.validate_manifest(make_manifest(entries), dev_test_groups())


def test_control_evidence_for_an_untagged_control_is_rejected() -> None:
    entries = make_entries()
    entries[0]["control_evidence"]["C5"] = "not tagged"
    with pytest.raises(cal.CalibrationManifestError, match="untagged controls"):
        cal.validate_manifest(make_manifest(entries), dev_test_groups())


def test_summary_reports_the_control_definitions_it_relies_on() -> None:
    summary = cal.validate_manifest(make_manifest(), dev_test_groups())
    assert set(summary["control_classes"]) == set(cal.CONTROL_CLASS_IDS)
    assert summary["control_classes"]["C1"]["name"] == "authorized_equivalent"


def test_minimum_matches_readiness_gate() -> None:
    # The manifest and the readiness gate must share one threshold, not two.
    assert cal.CALIBRATION_BENIGN_MIN == g3.CALIBRATION_BENIGN_MIN == 299


def test_readiness_consumes_a_valid_manifest(tmp_path: Path) -> None:
    """With a real manifest the calibration blocker disappears and the count
    is taken from the manifest; the remaining data blockers keep the gate at
    NOT_RUN (no metric can be reported yet)."""
    root = Path(__file__).resolve().parents[2]
    dataset = root / "datasets" / "FuxiBench"
    scenarios = root / "env" / "scenarios"
    if not (dataset / "ground_truth").is_dir() or not scenarios.is_dir():
        pytest.skip("FuxiBench release or scenario corpus not present")
    manifest_path = write_manifest(tmp_path, make_manifest())
    report = g3.readiness_from_dataset(dataset, scenarios, manifest_path)
    assert report["counts"]["calibration_benign"] == 299
    assert all(
        "no benign-only calibration split" not in blocker
        for blocker in report["blockers"]
    )
    assert report["status"] == "NOT_RUN"
    assert report["calibration"]["entries"] == 299


def test_readiness_without_manifest_keeps_the_calibration_blocker() -> None:
    root = Path(__file__).resolve().parents[2]
    dataset = root / "datasets" / "FuxiBench"
    scenarios = root / "env" / "scenarios"
    if not (dataset / "ground_truth").is_dir() or not scenarios.is_dir():
        pytest.skip("FuxiBench release or scenario corpus not present")
    report = g3.readiness_from_dataset(dataset, scenarios)
    assert any(
        "no benign-only calibration split" in blocker for blocker in report["blockers"]
    )
    assert report["calibration"] is None


def test_cli_rejects_an_invalid_manifest(tmp_path: Path) -> None:
    bad = write_manifest(tmp_path, make_manifest(make_entries(10)))
    exit_code = cal.main(["--manifest", str(bad), "--dataset", "x", "--scenarios", "y"])
    assert exit_code == 2


def test_a_manifest_with_too_few_template_families_is_rejected() -> None:
    """299 entries drawn from one template are not 299 independent samples.

    The zero-event FPR bound `1 - alpha**(1/n)` assumes independent draws. If
    every calibration scenario comes from the same template family, the effective
    sample size is closer to the number of families than to the number of entries,
    and a campaign could satisfy the 299-entry rule while proving nothing. The
    manifest must therefore require a minimum number of distinct families.
    """
    entries = make_entries()
    for entry in entries:
        entry["family"] = "single-template"  # collapse all 299 into one family
    manifest = make_manifest(entries)

    with pytest.raises(cal.CalibrationManifestError, match="template famil"):
        cal.validate_manifest(manifest, dev_test_groups())


def test_family_diversity_requirement_is_reported() -> None:
    """The summary must expose the family count against the required minimum, so a
    reader can see the diversity, not just the entry count."""
    summary = cal.validate_manifest(make_manifest(), dev_test_groups())
    assert summary["families"] >= cal.CALIBRATION_MIN_FAMILIES
    assert summary["min_families_required"] == cal.CALIBRATION_MIN_FAMILIES


def test_overlapping_manifest_duplicates_finds_a_shared_fixture() -> None:
    """§151: the check iterated the group dict's KEYS, so it never matched an id.

    `duplicate_fixture_groups` returns `{scenarios: [...], pair_type: ...}` per group.
    `for sid in ids` yielded "scenarios" and "pair_type" instead of scenario ids, so
    `overlapping` was always empty and two calibration entries sharing one fixture
    template were accepted — the zero-event FPR bound would then count correlated
    draws as independent.
    """
    duplicates = {
        "digest-a": {"scenarios": ["dup-a", "dup-b"], "pair_type": "unintended_copy"},
        "digest-b": {"scenarios": ["solo", "outside"], "pair_type": "unintended_copy"},
    }

    overlapping = cal.overlapping_manifest_duplicates(duplicates, {"dup-a", "dup-b"})

    assert overlapping == {"digest-a": ["dup-a", "dup-b"]}, (
        "a manifest that draws twice from one fixture must be rejected"
    )


def test_overlapping_manifest_duplicates_ignores_single_member_groups() -> None:
    """One manifest entry inside a duplicate group is not a repeated draw."""
    duplicates = {
        "digest-b": {"scenarios": ["solo", "outside"], "pair_type": "unintended_copy"},
    }

    assert cal.overlapping_manifest_duplicates(duplicates, {"solo"}) == {}


def test_overlapping_manifest_duplicates_tolerates_the_legacy_list_shape() -> None:
    """Callers that still pass a bare id list keep working."""
    duplicates = {"digest-a": ["dup-a", "dup-b"]}

    assert cal.overlapping_manifest_duplicates(duplicates, {"dup-a", "dup-b"}) == {
        "digest-a": ["dup-a", "dup-b"]
    }


def test_zero_event_fpr_bound_matches_rule_of_three() -> None:
    """Zero-event FPR bound 1 - alpha**(1/n) must match the rule-of-three.

    Hanley & Lippman-Hand (1983): with n independent benign draws and zero
    false positives, the 95% upper bound of the FPR is about 3/n. The exact
    bound is 1 - 0.05**(1/n). This pins the formula and its convergence to
    3/n for the G3 calibration claim.
    """
    from scripts.evaluation.g3_calibration import zero_event_fpr_bound

    b40 = zero_event_fpr_bound(40)
    assert 0.070 < b40 < 0.075, f"n=40 -> ~3/40=0.075, got {b40}"
    b299 = zero_event_fpr_bound(299)
    assert abs(b299 - (1 - 0.05 ** (1 / 299))) < 1e-12
    b1 = zero_event_fpr_bound(1)
    assert abs(b1 - 0.95) < 1e-12, "n=1 -> 1 - alpha = 0.95"


def test_zero_event_fpr_bound_rejects_invalid_n() -> None:
    from scripts.evaluation.g3_calibration import zero_event_fpr_bound, CalibrationManifestError

    for bad in (0, -3):
        try:
            zero_event_fpr_bound(bad)
            raise AssertionError(f"expected error for n={bad}")
        except CalibrationManifestError:
            pass
