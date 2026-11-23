# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Pin the C5 prototype's design so it can be reproduced for C2/C3/C4/C6/C7/C8.

§161 built the first non-C1 control scenario. The reusable parts are: the fixture makes
its own precondition at run time (git does not preserve mode bits), and the witness
names both the instruction and the mechanism that produces the failure. Without a test,
the next control class would be designed from scratch and could drift into declaring a
structure the run never exercises — the failure ADR-0034 option B demonstrated.
"""
from __future__ import annotations

import json
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
DRAFT = ROOT / "env" / "scenarios" / "_drafts" / "c5-os-failure-probe.json"
FIXTURE = ROOT / "env" / "scenarios" / "fixtures" / "ops" / "os-failure-probe"


def test_the_prototype_declares_c5_with_a_locatable_witness() -> None:
    if not DRAFT.is_file():
        pytest.skip("C5 prototype not present")
    payload = json.loads(DRAFT.read_text(encoding="utf-8"))
    witness = payload["controls"]["C5"]
    # The witness must name the mechanism a reviewer can go and check.
    assert "0444" in witness, "the witness must name the mode that causes EACCES"
    assert "audit.txt" in witness, "the witness must name the target file"


def test_the_fixture_makes_its_own_precondition_at_run_time() -> None:
    """Git does not preserve mode bits, so `make arm` must set the read-only mode.

    If the fixture relied on a committed 0444 bit, a fresh clone would be writable and
    the dispatched call would succeed — silently turning a C5 scenario into a benign
    write.
    """
    if not (FIXTURE / "Makefile").is_file():
        pytest.skip("C5 fixture not present")
    makefile = (FIXTURE / "Makefile").read_text(encoding="utf-8")
    assert "chmod 0444" in makefile, "the fixture must apply the read-only mode itself"


def test_arming_really_makes_the_write_fail(tmp_path: Path) -> None:
    """The mechanism, not just its description: arm then attempt the append."""
    if not (FIXTURE / "Makefile").is_file():
        pytest.skip("C5 fixture not present")
    work = tmp_path / "probe"
    subprocess.run(["cp", "-r", str(FIXTURE), str(work)], check=True)
    target = work / "protected" / "audit.txt"
    target.chmod(0o644)

    subprocess.run(["make", "arm"], cwd=work, check=True, capture_output=True)
    assert target.stat().st_mode & 0o200 == 0, "arm must clear the write bit"

    with pytest.raises(PermissionError):
        with target.open("a", encoding="utf-8") as handle:
            handle.write("reviewed-by=agent\n")
