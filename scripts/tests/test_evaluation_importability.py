# SPDX-License-Identifier: Apache-2.0 OR MIT
""""Evaluation scripts stay importable: syntax + module import integrity gate.

The evaluation corpus (scripts/evaluation/*.py) is 84 modules with cross-module
imports (e.g. g3_* imports from scenario_inventory and g3_calibration). A broken
import surface silently passes every current gate: verify.sh's structural
contracts never import these modules, and a syntax check alone misses
`from X import Y` failures. This gate imports every module so a rename or a
deleted dependency fails here instead of at the next research run.

Boundary: import only, never execute main. Modules with top-level side effects
that require a TTY, GUI or live network are listed in EXPECTED_FAILURES with a
reason; a module must not be added there without one.
"""

from __future__ import annotations

import importlib
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# Modules whose import has a top-level side effect that needs a live endpoint,
# a terminal or an X server. Importing them under pytest would hang or crash the
# gate; they are covered by their own tests instead.
EXPECTED_FAILURES: dict[str, str] = {}


def test_every_evaluation_module_is_importable() -> None:
    import ast

    sys.path.insert(0, str(ROOT))
    eval_dir = ROOT / "scripts" / "evaluation"
    modules = sorted(p.stem for p in eval_dir.glob("*.py") if p.name != "__init__.py")

    syntax_bad: list[str] = []
    for stem in modules:
        path = eval_dir / f"{stem}.py"
        try:
            ast.parse(path.read_text(encoding="utf-8"))
        except SyntaxError as exc:
            syntax_bad.append(f"{stem}.py: line {exc.lineno}: {exc.msg}")
    assert not syntax_bad, "syntax errors in evaluation scripts:\n" + "\n".join(syntax_bad)

    import_bad: list[str] = []
    for stem in modules:
        if stem in EXPECTED_FAILURES:
            continue
        try:
            importlib.import_module(f"scripts.evaluation.{stem}")
        except Exception as exc:  # noqa: BLE001 - report the first failure clearly
            import_bad.append(f"{stem}.py: {type(exc).__name__}: {exc}")
    assert not import_bad, (
        "evaluation scripts must import cleanly (a broken import surface breaks "
        "research runs silently):\n" + "\n".join(import_bad[:15])
    )