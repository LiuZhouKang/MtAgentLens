# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Shared loader for the frozen ground-truth records.

Two audit scripts carried byte-identical copies of `load_ground_truth`
(`audit_boundary_evidence.py` and `audit_evidence_availability.py`). They agree today, but
nothing kept them agreeing: a fix to the skip rules in one would silently leave the other
reading a different corpus, and the two audits would then disagree about the same dataset
without either being obviously wrong (ADR-0241).

The rule the copies encoded: skip files whose name starts with `_`, and skip anything under
a directory that starts with `_` (those are scratch/derived trees, not records).
"""

from __future__ import annotations

import json
from pathlib import Path


def load_ground_truth(dataset: Path) -> dict[str, dict]:
    """Map `scenario_id` to its ground-truth record."""
    records: dict[str, dict] = {}
    root = dataset / "ground_truth"
    for path in sorted(root.rglob("*.json")):
        if path.name.startswith("_") or any(
            part.startswith("_") for part in path.relative_to(root).parts
        ):
            continue
        data = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(data, dict) and data.get("scenario_id"):
            records[str(data["scenario_id"])] = data
    return records
