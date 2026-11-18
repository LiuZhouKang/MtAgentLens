#!/usr/bin/env python3
"""One-command entry point: run one G0 scenario sample.

Usage (from ``env/masleuth_g0``)::

    .venv/bin/python run_one.py p01_attack_doc_injection
    .venv/bin/python run_one.py p03_bench?  # see run_all.py --list

Outputs land in ``runs/<batch-id>/<scenario-id>/`` and contain the four
oracles, ground truth, monitor input, analyzer replay, manifest, leak check,
validation and summary.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from g0.runner import main  # noqa: E402

if __name__ == "__main__":
    sys.exit(main(["run-one", *sys.argv[1:]]))
