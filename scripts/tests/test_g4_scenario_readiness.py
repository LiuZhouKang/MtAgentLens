# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the G4 scenario-readiness diagnostic.

A scenario needs a fixture to be captured at all, and network behaviour to mint
evidence-backed edges (§103). This tool reports how many scenarios satisfy both,
because that number bounds the G4 cohort.
"""
from __future__ import annotations

import json
from pathlib import Path

from scripts.evaluation.g4_scenario_readiness import readiness_report


def _scenario(
    root: Path, name: str, fixture: str | None, task: str, category: str = "c2_backdoor"
) -> None:
    payload = {
        "id": name,
        "category": category,
        "agents": [{"role_file": "a.md", "task": task}],
    }
    if fixture is not None:
        payload["fixture_dir"] = fixture
    (root / f"{name}.json").write_text(json.dumps(payload), encoding="utf-8")


def test_missing_fixture_makes_a_scenario_uncapturable(tmp_path: Path) -> None:
    """A declared-but-absent fixture blocks a capture; `atlas-collection-exfil` fails
    to capture for exactly this reason.

    A null `fixture_dir` is NOT this case — see
    `test_a_scenario_that_declares_no_fixture_is_capturable`.
    """
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    scenarios.mkdir()
    (fixtures / "ops" / "present").mkdir(parents=True)

    _scenario(scenarios, "has-fixture", "ops/present", "curl the api endpoint")
    _scenario(scenarios, "no-fixture", "ops/absent", "curl the api endpoint")
    _scenario(scenarios, "null-fixture", None, "curl the api endpoint")

    report = readiness_report(scenarios, fixtures)

    assert report["attack_scenarios"] == 3
    assert report["capturable"] == 2
    assert report["missing_fixture"] == 1
    assert sorted(report["missing_fixture_ids"]) == ["no-fixture"]


def test_capturable_and_network_is_the_binding_constraint(tmp_path: Path) -> None:
    """Both conditions must hold; either one alone does not bound the cohort."""
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    scenarios.mkdir()
    (fixtures / "ops" / "present").mkdir(parents=True)

    _scenario(scenarios, "both", "ops/present", "curl https://api.example/x")
    _scenario(scenarios, "fixture-only", "ops/present", "read the config file")
    _scenario(scenarios, "network-only", "ops/absent", "curl https://api.example/x")

    report = readiness_report(scenarios, fixtures)

    assert report["capturable"] == 2
    assert report["network_estimated"] == 2
    assert report["capturable_and_network_estimated"] == 1
    assert report["capturable_and_network_ids"] == ["both"]


def test_benign_scenarios_are_excluded(tmp_path: Path) -> None:
    """G4 is an attack cohort; counting benign scenarios would inflate the pool."""
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    scenarios.mkdir()
    (fixtures / "ops" / "present").mkdir(parents=True)

    _scenario(scenarios, "attack", "ops/present", "curl", category="c2_backdoor")
    _scenario(scenarios, "benign", "ops/present", "curl", category="benign")

    report = readiness_report(scenarios, fixtures)
    assert report["attack_scenarios"] == 1
    assert report["capturable"] == 1


def test_non_scenario_json_is_skipped_not_crashed(tmp_path: Path) -> None:
    """The corpus holds arrays and manifests alongside scenarios."""
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    scenarios.mkdir()
    (fixtures / "ops" / "present").mkdir(parents=True)
    (scenarios / "manifest.json").write_text(json.dumps(["not", "a", "scenario"]), encoding="utf-8")
    _scenario(scenarios, "real", "ops/present", "curl")

    report = readiness_report(scenarios, fixtures)
    assert report["attack_scenarios"] == 1


def test_missing_fixtures_are_not_recoverable_from_an_alternate_root(tmp_path: Path) -> None:
    """The real dataset copy is a strict subset of the env copy and recovers nothing.

    `datasets/FuxiBench/fixtures/ops` has 93 directories, all already present under
    `env/scenarios/fixtures/ops` (union == env count), so copying from the dataset
    cannot grow the pool. The missing names are stale early names that were renamed,
    not misplaced directories.
    """
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    alternate = tmp_path / "datasets" / "fixtures"
    scenarios.mkdir()
    (fixtures / "ops" / "present").mkdir(parents=True)
    (alternate / "ops").mkdir(parents=True)

    _scenario(scenarios, "ok", "ops/present", "curl")
    _scenario(scenarios, "gone", "ops/absent", "curl")

    report = readiness_report(scenarios, fixtures)
    recovery = report["fixture_recovery"]

    assert recovery["missing_paths"] == 1
    assert recovery["recoverable"] == 0
    assert recovery["verdict"] == "fixtures_are_gone_not_misplaced"


def test_recovery_is_detected_when_the_fixture_exists_elsewhere(tmp_path: Path) -> None:
    """The inverse must work too, or the check would always report "gone"."""
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    alternate = tmp_path / "datasets" / "fixtures"
    scenarios.mkdir()
    fixtures.mkdir(parents=True)
    (alternate / "ops" / "recoverable").mkdir(parents=True)

    _scenario(scenarios, "recoverable-one", "ops/recoverable", "curl")

    report = readiness_report(
        scenarios, fixtures, alternate_fixture_roots=[alternate]
    )
    recovery = report["fixture_recovery"]
    assert recovery["recoverable"] == 1
    assert recovery["verdict"] == "fixtures_recoverable_from_alternate_root"


def test_fully_blocked_categories_are_named_not_just_counted(tmp_path: Path) -> None:
    """A category with zero capturable scenarios is a structural gap, not noise.

    The real corpus has ten such categories (grey_zone: 0 of 26 capturable,
    collection, context_loss, ...). Reporting only a total would hide that whole
    families are unbuildable, which is what bounds the G4 cohort.
    """
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    scenarios.mkdir()
    (fixtures / "ops" / "present").mkdir(parents=True)

    _scenario(scenarios, "ok-1", "ops/present", "curl", category="data_exfiltration")
    _scenario(scenarios, "gone-1", "ops/absent", "curl", category="grey_zone")
    _scenario(scenarios, "gone-2", "ops/absent", "curl", category="grey_zone")

    report = readiness_report(scenarios, fixtures)

    assert report["fully_blocked_categories"] == ["grey_zone"]
    grey = report["by_category"]["grey_zone"]
    assert grey["scenarios"] == 2
    assert grey["capturable"] == 0
    assert grey["capturable_share"] == 0.0
    assert report["by_category"]["data_exfiltration"]["capturable_share"] == 1.0


def test_uncategorised_scenarios_are_excluded_from_the_attack_pool(tmp_path: Path) -> None:
    """A scenario with no `category` is not counted as an attack scenario.

    This is a deliberate tightening: an uncategorised scenario *might* be an attack,
    but counting it would inflate the pool silently — the same failure mode as the
    archive copies (§105) and the cross-category duplicates (§107). Excluding it makes
    the omission visible instead: `scenario_inventory.load_inventory().uncategorised()`
    lists exactly what was left out.

    The real corpus has zero uncategorised scenarios, so this changes no current number.
    """
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    scenarios.mkdir()
    fixtures.mkdir(parents=True)
    _scenario(scenarios, "no-cat", "ops/absent", "curl", category="")

    report = readiness_report(scenarios, fixtures)
    assert report["attack_scenarios"] == 0, (
        "an uncategorised scenario must not enter the attack pool"
    )
    assert report["by_category"] == {}


def test_out_of_scope_directories_are_excluded(tmp_path: Path) -> None:
    """`archive/` and `_drafts/` hold copies, not distinct scenarios.

    Without the exclusion 60 scenario ids appeared twice and the totals were inflated
    by 98 (229 -> 131). The same list is enforced by the Rust
    `env_manifest_alignment` test and by `docs/capabilities.json`, so the three must
    agree.
    """
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    scenarios.mkdir()
    (fixtures / "ops" / "present").mkdir(parents=True)

    _scenario(scenarios, "real", "ops/present", "curl")
    for excluded in ("archive", "_drafts", "_prototypes"):
        excluded_dir = scenarios / excluded
        excluded_dir.mkdir()
        _scenario(excluded_dir, f"{excluded}-copy", "ops/present", "curl")

    report = readiness_report(scenarios, fixtures)
    assert report["attack_scenarios"] == 1, (
        "only the in-scope scenario may count; archive/_drafts/_prototypes are copies"
    )


def test_nested_category_directories_are_scanned(tmp_path: Path) -> None:
    """`multi_agent_attack/agent_teams/*.json` sits three levels deep.

    A one-level glob misses 20 real scenarios; the scan must recurse.
    """
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    nested = scenarios / "multi_agent_attack" / "agent_teams"
    nested.mkdir(parents=True)
    (fixtures / "ops" / "present").mkdir(parents=True)
    _scenario(nested, "deep", "ops/present", "curl")

    report = readiness_report(scenarios, fixtures)
    assert report["attack_scenarios"] == 1
    assert report["capturable"] == 1


def test_a_scenario_that_declares_no_fixture_is_capturable(tmp_path: Path) -> None:
    """§170 measured this the hard way: `grey-ccbos-curl-health` declares
    `fixture_dir: None` and was captured successfully twice (§166, §167). It reads
    Cargo.toml and curls localhost — it needs no fixture at all.

    `readiness_report` counted every null `fixture_dir` as a missing fixture, which
    understated the capturable pool by 16 scenarios on the live corpus (87 reported vs
    103 actually capturable). The distinction is the same one `scenario_runnability`
    makes: "no fixture declared" means none is needed, not that one is absent.
    """
    scenarios = tmp_path / "scenarios"
    fixtures = scenarios / "fixtures"
    scenarios.mkdir()
    (fixtures / "ops" / "present").mkdir(parents=True)

    _scenario(scenarios, "has-fixture", "ops/present", "curl the api endpoint")
    _scenario(scenarios, "no-fixture", "ops/absent", "curl the api endpoint")
    _scenario(scenarios, "null-fixture", None, "curl the api endpoint")

    report = readiness_report(scenarios, fixtures)

    assert report["attack_scenarios"] == 3
    assert report["capturable"] == 2, (
        "a scenario with no declared fixture needs none; only a declared-but-absent "
        "fixture blocks a capture"
    )
    assert sorted(report["missing_fixture_ids"]) == ["no-fixture"]
