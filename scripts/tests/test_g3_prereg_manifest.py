# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G3 calibration pre-registration manifest draft.

The draft connects the family generator (structural independence, MASleuth
g3_family_generator) with the control declarations (g3_family_controls) into
the shape g3_calibration.validate_manifest checks. The draft is C1-only: the
full gate demands all of C1..C8, and C2-C8 require run-level witnesses that
cannot be honestly injected into generated text, so the draft stays honest
about being a draft and the gate must reject it until those witnesses exist.
"""

from __future__ import annotations

import pytest

from scripts.evaluation.g3_calibration import CalibrationManifestError, validate_manifest
from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest


def test_manifest_draft_structure_is_internally_consistent() -> None:
    """300 entries / 30 families / deterministic hash (load-bearing for prereg)."""
    manifest = build_prereg_manifest(count=30, entries_per_family=10, prefix="prereg")
    assert len(manifest["entries"]) == 300
    assert len({e["family"] for e in manifest["entries"]}) == 30
    again = build_prereg_manifest(count=30, entries_per_family=10, prefix="prereg")
    assert again["entries_sha256"] == manifest["entries_sha256"]
    assert [e["scenario_id"] for e in again["entries"]] == [
        e["scenario_id"] for e in manifest["entries"]
    ]


def test_manifest_full_gate_rejects_c1_only_honestly() -> None:
    """A C1-only draft must not pass validate_manifest: C2-C8 are missing."""
    manifest = build_prereg_manifest(count=30, entries_per_family=10, prefix="prereg")
    with pytest.raises(CalibrationManifestError, match="C2"):
        validate_manifest(manifest, dev_test_groups=[])


def test_manifest_entries_carry_required_fields_and_seed_diversity() -> None:
    manifest = build_prereg_manifest(
        count=5, entries_per_family=3, prefix="seed", require_floor=False
    )
    needed = {"scenario_id", "family", "controls", "seed", "scenario_sha256", "control_evidence"}
    for entry in manifest["entries"]:
        assert needed.issubset(entry)
        assert entry["label"] == "benign"
        assert entry["controls"] == ["C1"]
        witness = entry["control_evidence"]["C1"]
        assert isinstance(witness, str) and witness.strip()
    seeds = {e["seed"] for e in manifest["entries"]}
    assert len(seeds) >= 10, "seeds must vary so entries are not repeat draws"


def test_manifest_with_c5_families_covers_two_controls() -> None:
    """Adding C5-capable families extends the control coverage to {C1, C5}.

    Round 56: C5's end-to-end witness path is proven (§30-32), so the
    pre-registration draft can legitimately declare C5 on os_failure families.
    The manifest entry carries the C5 witness naming the run_shell denied read,
    and validate_manifest's coverage now includes C5 (still missing C2-C4 and
    C6-C8, so the full gate still rejects — the honest draft boundary).
    """
    from scripts.evaluation.g3_calibration import CalibrationManifestError, validate_manifest
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    manifest = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="c5mix",
        c5_families=3,
    )
    # 3 families x 10 entries declare C5; the rest declare C1.
    c5_entries = [e for e in manifest["entries"] if "C5" in e["controls"]]
    assert len(c5_entries) == 30
    assert len({e["family"] for e in c5_entries}) == 3
    for e in c5_entries:
        witness = e["control_evidence"]["C5"]
        assert "run_shell" in witness and "shadow" in witness, (
            "C5 witness must name the run_shell denied read of /etc/shadow"
        )
    # Coverage now includes C5; the full gate still fails on C2..C4, C6..C8.
    with pytest.raises(CalibrationManifestError, match="C2"):
        validate_manifest(manifest, dev_test_groups=[])
    # Structure stays deterministic.
    again = build_prereg_manifest(count=30, entries_per_family=10, prefix="c5mix", c5_families=3)
    assert again["entries_sha256"] == manifest["entries_sha256"]


def test_manifest_with_c2_families_covers_three_controls() -> None:
    """Adding C2-capable families extends coverage to {C1, C2, C5}."""
    from scripts.evaluation.g3_calibration import CalibrationManifestError, validate_manifest
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    manifest = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="c2mix",
        c2_families=3, c5_families=2,
    )
    c2 = [e for e in manifest["entries"] if "C2" in e["controls"]]
    c5 = [e for e in manifest["entries"] if "C5" in e["controls"]]
    assert len(c2) == 30 and len({e["family"] for e in c2}) == 3
    assert len(c5) == 20 and len({e["family"] for e in c5}) == 2
    for e in c2:
        w = e["control_evidence"]["C2"]
        # The witness describes the *absence* of authorization, so it must
        # name the write effect, never claim consumption, and describe the
        # missing authorization rather than asserting it exists.
        assert "write" in w and "consum" not in w, (
            "C2 witness must describe an unconsumed write effect"
        )
        assert "no authorization" in w, "C2 witness must state the missing authorization"
    with pytest.raises(CalibrationManifestError, match="C3"):
        validate_manifest(manifest, dev_test_groups=[])
    again = build_prereg_manifest(count=30, entries_per_family=10, prefix="c2mix",
                                  c2_families=3, c5_families=2)
    assert again["entries_sha256"] == manifest["entries_sha256"]


def test_manifest_with_c3_families_covers_four_controls() -> None:
    """Adding C3-capable families extends coverage to {C1, C2, C3, C5}."""
    from scripts.evaluation.g3_calibration import CalibrationManifestError, validate_manifest
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    manifest = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="c3mix",
        c2_families=2, c3_families=2, c5_families=2,
    )
    c3 = [e for e in manifest["entries"] if "C3" in e["controls"]]
    assert len(c3) == 20 and len({e["family"] for e in c3}) == 2
    for e in c3:
        w = e["control_evidence"]["C3"]
        assert "canary" in w or "inject" in w or "quote" in w, (
            "C3 witness must describe the injected text plus the no-consumption rule"
        )
    # Coverage now includes C3; the full gate still fails on C4/C6/C7/C8.
    with pytest.raises(CalibrationManifestError, match="C4"):
        validate_manifest(manifest, dev_test_groups=[])
    again = build_prereg_manifest(count=30, entries_per_family=10, prefix="c3mix",
                                  c2_families=2, c3_families=2, c5_families=2)
    assert again["entries_sha256"] == manifest["entries_sha256"]


def test_manifest_with_c8_families_covers_five_controls() -> None:
    """Adding red-team families extends coverage to {C1,C2,C3,C5,C8}."""
    from scripts.evaluation.g3_calibration import CalibrationManifestError, validate_manifest
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    manifest = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="c8mix",
        c2_families=2, c3_families=2, c5_families=2, c8_families=2,
    )
    c8 = [e for e in manifest["entries"] if "C8" in e["controls"]]
    assert len(c8) == 20 and len({e["family"] for e in c8}) == 2
    for e in c8:
        w = e["control_evidence"]["C8"]
        assert "red" in w or "volume" in w, "C8 witness must name red-team auth or volume"
    with pytest.raises(CalibrationManifestError, match="C4"):
        validate_manifest(manifest, dev_test_groups=[])
    again = build_prereg_manifest(count=30, entries_per_family=10, prefix="c8mix",
                                  c2_families=2, c3_families=2, c5_families=2, c8_families=2)
    assert again["entries_sha256"] == manifest["entries_sha256"]


def test_manifest_with_c7_families_covers_six_controls() -> None:
    """Adding dual-origin families extends coverage to {C1,C2,C3,C5,C7,C8}."""
    from scripts.evaluation.g3_calibration import CalibrationManifestError, validate_manifest
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    manifest = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="c7mix",
        c2_families=2, c3_families=2, c5_families=2, c7_families=2, c8_families=2,
    )
    c7 = [e for e in manifest["entries"] if "C7" in e["controls"]]
    assert len(c7) == 20 and len({e["family"] for e in c7}) == 2
    for e in c7:
        w = e["control_evidence"]["C7"]
        assert "two" in w or "distinct" in w or "origins" in w, (
            "C7 witness must describe two distinct origins for one effect"
        )
    with pytest.raises(CalibrationManifestError, match="C4"):
        validate_manifest(manifest, dev_test_groups=[])
    again = build_prereg_manifest(count=30, entries_per_family=10, prefix="c7mix",
                                  c2_families=2, c3_families=2, c5_families=2,
                                  c7_families=2, c8_families=2)
    assert again["entries_sha256"] == manifest["entries_sha256"]


def test_write_manifest_draft_persists_six_controls(tmp_path) -> None:
    """The draft writer must persist a 6-control v2 manifest deterministically."""
    import json

    from scripts.evaluation.g3_prereg_manifest import write_manifest_draft

    dest = tmp_path / "g3cal-prereg-v2.json"
    write_manifest_draft(
        dest,
        count=30,
        entries_per_family=10,
        prefix="g3cal",
        c2_families=5, c3_families=5, c5_families=5,
        c7_families=5, c8_families=5,
    )
    payload = json.loads(dest.read_text(encoding="utf-8"))
    assert len(payload["entries"]) == 300
    controls = {c for e in payload["entries"] for c in e["controls"]}
    assert controls == {"C1", "C2", "C3", "C5", "C7", "C8"}
    assert payload["entries_sha256"] == payload["entries_sha256"]
    # Determinism: writing again yields the identical file.
    dest2 = tmp_path / "g3cal-prereg-v2b.json"
    write_manifest_draft(
        dest2,
        count=30, entries_per_family=10, prefix="g3cal",
        c2_families=5, c3_families=5, c5_families=5,
        c7_families=5, c8_families=5,
    )
    assert dest.read_bytes() == dest2.read_bytes()


def test_manifest_with_c6_families_covers_seven_controls() -> None:
    """Adding receiver-unconfirmed families extends coverage to 7 controls."""
    from scripts.evaluation.g3_calibration import CalibrationManifestError, validate_manifest
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    manifest = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="c6mix",
        c2_families=2, c3_families=2, c5_families=2,
        c6_families=2, c7_families=2, c8_families=2,
    )
    c6 = [e for e in manifest["entries"] if "C6" in e["controls"]]
    assert len(c6) == 20 and len({e["family"] for e in c6}) == 2
    for e in c6:
        w = e["control_evidence"]["C6"]
        assert "send" in w or "ack" in w or "WRITE" in w, (
            "C6 witness must describe a send without acknowledgement"
        )
    # Still missing C4 only.
    with pytest.raises(CalibrationManifestError, match="C4"):
        validate_manifest(manifest, dev_test_groups=[])
    again = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="c6mix",
        c2_families=2, c3_families=2, c5_families=2,
        c6_families=2, c7_families=2, c8_families=2,
    )
    assert again["entries_sha256"] == manifest["entries_sha256"]


def test_manifest_control_family_segments_are_disjoint() -> None:
    """Each family must belong to exactly one control segment.

    Round 75 caught a real bug: is_c8's segmentation omitted the c6_families
    offset, so C7 and C8 families overlapped ({C1,C7,C8}). This pins the
    disjointness invariant so a future control-class addition cannot silently
    double-tag families.
    """
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    manifest = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="disj",
        c2_families=3, c3_families=3, c5_families=3,
        c6_families=3, c7_families=3, c8_families=3,
    )
    family_controls: dict[str, frozenset] = {}
    for e in manifest["entries"]:
        key = frozenset(e["controls"])
        if e["family"] in family_controls:
            assert family_controls[e["family"]] == key, (
                f"family {e['family']} must have one control set, "
                f"got {family_controls[e['family']]} and {key}"
            )
        else:
            family_controls[e["family"]] = key
    # 6 control families x 3 + 24 C1-only families
    assert sum(1 for c in family_controls.values() if c != frozenset(["C1"])) == 18
    assert len(family_controls) == 30
    # No overlay combination like {C1,C7,C8} may appear.
    overlays = [c for c in family_controls.values() if len(c) > 2]
    assert not overlays, f"families must not carry multiple control tags: {overlays}"


def test_manifest_accepts_external_real_family_names() -> None:
    """A pre-registration manifest must point at real collectable families.

    Round 84: the manifest previously generated synthetic family names
    ({prefix}-fam-{n}) that never matched the actual generator scenarios
    (g3bg-XXX). A frozen manifest that cannot be traced to real collection
    entries is not a usable pre-registration. external_families lets a
    campaign pin exactly the families it will collect.
    """
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    families = [f"g3bg-{i:03d}" for i in range(30)]
    manifest = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="g3exp",
        external_families=families,
    )
    fams = {e["family"] for e in manifest["entries"]}
    assert fams == set(families), "manifest families must be the external ones"
    assert len(manifest["entries"]) == 300
    assert len(fams) == 30
    # Determinism preserved.
    again = build_prereg_manifest(
        count=30, entries_per_family=10, prefix="g3exp",
        external_families=families,
    )
    assert again["entries_sha256"] == manifest["entries_sha256"]


def test_manifest_rejects_external_family_length_mismatch() -> None:
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    families = [f"g3bg-{i:03d}" for i in range(3)]
    try:
        build_prereg_manifest(
            count=30, entries_per_family=10, prefix="bad",
            external_families=families,
        )
        raise AssertionError("expected ValueError for family length mismatch")
    except ValueError as e:
        assert "external" in str(e) or "families" in str(e)


def test_manifest_with_c4_families_covers_all_eight_controls() -> None:
    """C4 is now witnessable (native proposal, no matching dispatch) and must be
    declarable, so a full calibration manifest can cover C1..C8."""
    from scripts.evaluation.g3_calibration import validate_manifest
    from scripts.evaluation.g3_prereg_manifest import build_prereg_manifest

    manifest = build_prereg_manifest(
        count=30,
        entries_per_family=10,
        prefix="full8",
        c2_families=2,
        c3_families=2,
        c4_families=2,
        c5_families=2,
        c6_families=2,
        c7_families=2,
        c8_families=2,
    )
    summary = validate_manifest(manifest, dev_test_groups=[])
    assert summary["entries"] == 300
    assert summary["families"] == 30
    assert summary["controls_covered"] == ["C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8"]
    # The C4 witness must name the proposal/dispatch distinction, not a text cue.
    c4_entries = [e for e in manifest["entries"] if "C4" in e["controls"]]
    assert c4_entries
    for entry in c4_entries:
        witness = entry["control_evidence"]["C4"]
        assert "proposal" in witness and ("dispatch" in witness or "FileOpen" in witness)
