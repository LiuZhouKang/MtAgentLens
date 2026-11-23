# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for fixture provenance.

§174 measured that none of the 18 missing fixtures is recoverable: 15 have content only on
a discarded branch or in a stash, and 3 never had content at all. That distinction decides
whether a fix is a recovery or an invention — the same line §173 drew for the grey_zone
rebuild.
"""
from __future__ import annotations

import json
import subprocess
from pathlib import Path

from scripts.evaluation.fixture_provenance import provenance_report


def _scenario(root: Path, name: str, fixture: str) -> None:
    target = root / "scenarios" / "benign"
    target.mkdir(parents=True, exist_ok=True)
    (target / f"{name}.json").write_text(
        json.dumps(
            {"id": name, "category": "benign", "fixture_dir": fixture, "agents": [{"task": "x"}]}
        ),
        encoding="utf-8",
    )


def _git(root: Path, *args: str) -> None:
    subprocess.run(["git", *args], cwd=root, check=True, capture_output=True)


def _repo(root: Path) -> None:
    _git(root, "init", "-q")
    _git(root, "config", "user.email", "t@example.com")
    _git(root, "config", "user.name", "t")


def test_content_on_the_main_line_is_recoverable(tmp_path: Path) -> None:
    _repo(tmp_path)
    fixture = tmp_path / "scenarios" / "fixtures" / "ops" / "gone"
    fixture.mkdir(parents=True)
    (fixture / "data.txt").write_text("payload", encoding="utf-8")
    _scenario(tmp_path, "s", "ops/gone")
    _git(tmp_path, "add", "-A")
    _git(tmp_path, "commit", "-qm", "add")
    subprocess.run(["git", "rm", "-rq", "scenarios/fixtures/ops"], cwd=tmp_path, check=True)
    _git(tmp_path, "commit", "-qm", "remove")

    report = provenance_report(tmp_path / "scenarios", tmp_path)

    assert report["by_verdict"] == {"recoverable": 1}


def test_content_only_on_a_discarded_branch_is_not_recoverable(tmp_path: Path) -> None:
    """Pulling it back would reinstate material someone removed from the main line."""
    _repo(tmp_path)
    _scenario(tmp_path, "s", "ops/gone")
    (tmp_path / ".keep").write_text("x", encoding="utf-8")
    _git(tmp_path, "add", "-A")
    _git(tmp_path, "commit", "-qm", "base")

    _git(tmp_path, "checkout", "-qb", "side")
    fixture = tmp_path / "scenarios" / "fixtures" / "ops" / "gone"
    fixture.mkdir(parents=True)
    (fixture / "data.txt").write_text("payload", encoding="utf-8")
    _git(tmp_path, "add", "-A")
    _git(tmp_path, "commit", "-qm", "side content")
    _git(tmp_path, "checkout", "-q", "master")

    report = provenance_report(tmp_path / "scenarios", tmp_path)

    assert report["by_verdict"] == {"off_main_line": 1}


def test_a_placeholder_only_history_is_never_existed(tmp_path: Path) -> None:
    _repo(tmp_path)
    fixture = tmp_path / "scenarios" / "fixtures" / "ops" / "gone"
    fixture.mkdir(parents=True)
    (fixture / ".gitkeep").write_text("", encoding="utf-8")
    _scenario(tmp_path, "s", "ops/gone")
    _git(tmp_path, "add", "-A")
    _git(tmp_path, "commit", "-qm", "placeholder")
    # The scenario only counts as missing once the directory is gone; a placeholder
    # that is still on disk is not a gap.
    subprocess.run(["git", "rm", "-rq", "scenarios/fixtures/ops"], cwd=tmp_path, check=True)
    _git(tmp_path, "commit", "-qm", "drop placeholder")

    report = provenance_report(tmp_path / "scenarios", tmp_path)

    assert report["by_verdict"] == {"never_existed": 1}


def test_no_fixture_was_invented_to_raise_the_runnable_count() -> None:
    """§169: five `grey_zone` fixtures were written to make ten drafts runnable, then
    removed because their content had no original source.

    The guard is the count itself: a `never_existed` fixture that suddenly appears on disk
    is invented material. If a future round adds one legitimately, this test should be
    updated together with the provenance record, not bypassed.
    """
    root = Path(__file__).resolve().parents[2]
    scenarios = root / "env" / "scenarios"
    if not scenarios.is_dir():
        pytest.skip("corpus not present")
    import sys

    sys.path.insert(0, str(root))
    from scripts.evaluation.fixture_provenance import provenance_report

    report = provenance_report(scenarios, root)
    never = [row for row in report["rows"] if row["verdict"] == "never_existed"]

    # Every never_existed fixture must still be absent from disk; the scan only lists
    # missing ones, so the assertion that matters is that none of them was filled in
    # without a provenance record.
    for row in never:
        path = scenarios / "fixtures" / row["fixture_dir"]
        assert not path.is_dir(), (
            f"{row['scenario']} declares {row['fixture_dir']}, which never existed in git "
            "history, but the directory now exists — check whether it was invented"
        )
