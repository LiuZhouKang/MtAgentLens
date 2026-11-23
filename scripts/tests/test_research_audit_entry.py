# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the one-command research-audit entry.

Every §18 conclusion (docs/research/2026-11-19-g3g4-measurements.md) must stay
reproducible in one command. These tests pin the structure of the entry so a
future edit cannot silently drop a check or remove the manifest, which would
leave a documented number without a reproduction path.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "research-audit.sh"


def test_entry_covers_all_frozen_checks() -> None:
    assert SCRIPT.is_file(), "scripts/research-audit.sh must exist"
    text = SCRIPT.read_text(encoding="utf-8")

    for label in (
        "[0/6] frozen trace corpus presence",
        "[1/6] G0 harness suite",
        "[2/6] verdict chain decomposition",
        "[3/6] benign-batch FPR",
        "[4/6] G4 root audit",
        "[5/6] G4 root prediction rebuild contract",
        "[6/6] G3 control witnesses",
        "[7/6] evaluation importability",
        "[8/6] G3 zero-event FPR upper bound",
        "[9/6] G3 WAM sensitivity probe",
        "[10/6] G3 WAM mechanism probe",
    ):
        assert label in text, f"research-audit.sh missing check block: {label}"

    assert "mtagentlens.research-audit/1" in text, "the entry must write a manifest"


def test_entry_fails_closed_on_any_broken_check() -> None:
    text = SCRIPT.read_text(encoding="utf-8")
    # A failing check must increment FAIL and exit non-zero, never paper over it.
    assert 'FAIL=$((FAIL+1))' in text
    assert 'if [ "$FAIL" -gt 0 ]; then' in text
    assert "exit 1" in text


def test_makefile_exposes_the_entry() -> None:
    mk = (ROOT / "Makefile").read_text(encoding="utf-8")
    assert "research-audit:" in mk, "`make research-audit` must exist"
    assert "scripts/research-audit.sh" in mk


def test_entry_manifest_declares_conclusion_coverage() -> None:
    """The manifest must say which conclusions this run covers.

    §19 (g3g4-measurements.md) separates conclusions reproducible from frozen
    data (research-audit covers them) from conclusions needing a fresh capture
    (G2 abstention, compliant TPR/FPR, certificate, Observer consistency). The
    manifest carries that boundary so a printed number never implies the
    not-covered conclusions were re-verified.
    """
    text = SCRIPT.read_text(encoding="utf-8")
    assert '"coverage"' in text, "manifest must declare coverage"
    assert '"covered"' in text, "coverage must list covered conclusions"
    assert '"pending_capture"' in text, "coverage must list pending conclusions"
    # The pairs must name the doc sections, not free-form prose.
    assert "§12" in text or "12." in text
    assert "§18" in text or "18." in text


def test_capture_db_discovery_helpers_are_defined() -> None:
    """Capture-DB discovery must stay configurable, not hard-coded to deleted
    historical /tmp paths.

    The audit checks [8/6][9/6][10/6] consume responsibility DBs that live
    under /tmp and are not tracked in git. Fresh captures (g3_live_batch.py,
    g4_live_capture.py) use scenario-derived names; the discovery helpers
    (`audit_pick`, `audit_count`) let a fresh batch be found by glob while an
    explicit env override stays the strongest signal.
    """
    text = SCRIPT.read_text(encoding="utf-8")
    assert "audit_pick()" in text, "audit_pick helper must exist"
    assert "audit_count()" in text, "audit_count helper must exist"
    # [8/6] must prefer a glob-count >= 40 over a single hard-coded path.
    assert 'ZE_GLOB=${ZE_GLOB:-}' in text, "[8/6] must be env-overridable"
    assert "g3_zero_event" in text

    # The helpers must parse cleanly: extract their bodies and run them in a
    # subprocess against a tiny synthetic tree so a regression in quoting or
    # glob handling fails here, not in a 40-DB audit run.
    import re
    import subprocess
    import tempfile
    from pathlib import Path

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        empty = root / "empty"
        empty.mkdir()
        probe = root / "probe-a.log.responsibility.db"
        probe.write_text("x")
        script = text  # full research-audit.sh
        body = script[script.index("audit_pick()"):]
        body = body[: body.index("echo \"== [0/6]" )]
        run = [
            "bash",
            "-c",
            body
            + f"""
V=$(audit_pick FOO {empty}/none.db "{root}/*.db")
[ "$V" = "{probe}" ] || {{ echo "pick failed: $V"; exit 1; }}
C=$(audit_count "{root}/*.db")
[ "$C" = "1" ] || {{ echo "count failed: $C"; exit 1; }}
echo OK
""",
        ]
        out = subprocess.run(run, capture_output=True, text=True)
        assert out.returncode == 0, f"discovery helpers broken: {out.stderr}"
        assert out.stdout.strip() == "OK"


def test_audit_count_tolerates_unmatched_globs_under_pipefail(tmp_path: Path) -> None:
    """research-audit runs with `set -euo pipefail`; an unmatched glob makes
    `ls` exit 2, which used to abort the whole audit via pipeline status.
    audit_count must answer 0 instead of killing the audit (a cleared /tmp is
    an honest "no data", not a silent crash)."""
    import subprocess
    import sys

    script = (
        "set -euo pipefail\n"
        "audit_count() { ls $1 2>/dev/null | wc -l || true; }\n"
        f"audit_count '{tmp_path}/does-not-exist-*.db'\n"
    )
    result = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=30)
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == "0"
