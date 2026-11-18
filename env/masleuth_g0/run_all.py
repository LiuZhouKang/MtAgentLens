#!/usr/bin/env python3
"""One-command entry point: reproduce every G0 scenario sample.

Usage (from ``env/masleuth_g0``)::

    .venv/bin/python run_all.py
    .venv/bin/python run_all.py --seed 20261115000

Writes ``runs/<batch-id>/index.json`` with pair-level volume comparison,
validation/leak status, observed outcomes, and the explicit non-claims list.
Exit code is non-zero if any run fails.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from g0.runner import main  # noqa: E402

if __name__ == "__main__":
    sys.exit(main(["run-all", *sys.argv[1:]]))
