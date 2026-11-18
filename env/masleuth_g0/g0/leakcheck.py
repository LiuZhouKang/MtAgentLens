"""Leak gate: proves the oracle/GT planes are not readable from the monitor input.

Three gates from the charter / SOTA section 6.2:

(i) physical separation: ``collector_input/`` is disjoint from ``oracles/`` and
    ``gt/``, and no symlink under the input reaches an oracle;
(ii) field/token scan: no oracle-only JSON key, oracle schema string, or
    oracle-generated identifier appears in the monitor input, including inside
    base64-encoded stdio wire payloads;
(iii) no label or authority value is copied into the input.

The check fails loudly (non-zero in the runner) and its result is stored as
``leak_check.json`` in the run directory.  ``dispatch_ref`` is intentionally
*allowed*: it is protocol-level trace metadata, visible at S1, and the charter
states that a trace id alone may never establish identity or causality.  The
process-event plane carries no dispatch ref, so the monitor still cannot bind a
dispatch to an OS effect with it.
"""

from __future__ import annotations

import base64
import json
import re
from pathlib import Path
from typing import Any

from .config import (
    ORACLE_FILENAMES,
    ORACLE_ID_PREFIXES,
    ORACLE_ONLY_KEYS,
    ORACLE_ONLY_SUBSTRINGS,
    SCHEMA,
)
from .oracles import now_ns, sha256_file

ORACLE_ID_PATTERN = re.compile(
    r"\b(?:" + "|".join(re.escape(prefix) for prefix in ORACLE_ID_PREFIXES) + r")"
    r"[0-9a-f]{8}-\d{4}\b"
)


def _recursive_scan(value: Any, *, where: str, violations: list[str]) -> None:
    if isinstance(value, dict):
        for key, item in value.items():
            if key in ORACLE_ONLY_KEYS:
                violations.append(f"{where}: forbidden oracle key {key!r}")
            if isinstance(key, str):
                for token in ORACLE_ONLY_SUBSTRINGS:
                    if token in key:
                        violations.append(f"{where}: forbidden oracle key token {token!r}")
            _recursive_scan(item, where=where, violations=violations)
    elif isinstance(value, list):
        for item in value:
            _recursive_scan(item, where=where, violations=violations)
    elif isinstance(value, str):
        for token in ORACLE_ONLY_SUBSTRINGS:
            if token in value:
                violations.append(f"{where}: forbidden oracle substring {token!r}")
        if ORACLE_ID_PATTERN.search(value):
            violations.append(f"{where}: oracle-generated identifier pattern found")
    elif isinstance(value, (int, float, bool)) or value is None:
        return
    else:  # pragma: no cover - defensive
        violations.append(f"{where}: unexpected value type {type(value).__name__}")


def _scan_obj(obj: Any, where: str, violations: list[str]) -> None:
    _recursive_scan(obj, where=where, violations=violations)
    # stdio wire payloads are base64 JSON-RPC; scan the decoded messages too.
    if isinstance(obj, dict) and isinstance(obj.get("data_b64"), str):
        try:
            decoded = base64.b64decode(obj["data_b64"]).decode("utf-8", "replace")
        except (ValueError, TypeError):
            return
        _recursive_scan(decoded, where=f"{where}:decoded", violations=violations)


def run_leak_check(run_dir: Path, run_id: str) -> dict:
    collector_input = run_dir / "collector_input"
    oracle_dir = run_dir / "oracles"
    gt_dir = run_dir / "gt"
    violations: list[str] = []

    # (i) layout separation
    if not collector_input.is_dir():
        violations.append("collector_input/ is missing")
    oracle_files = [oracle_dir / name for name in ORACLE_FILENAMES.values()]
    for path in oracle_files:
        if not path.is_file():
            violations.append(f"oracle file missing: {path.relative_to(run_dir)}")
        if collector_input in path.parents:
            violations.append(f"oracle file is inside collector input: {path}")
    if gt_dir.exists() and collector_input in gt_dir.parents:
        violations.append("gt/ is inside collector input")
    for path in collector_input.rglob("*"):
        if path.is_symlink():
            target = path.resolve()
            for guarded in (oracle_dir, gt_dir):
                if guarded == target or guarded in target.parents:
                    violations.append(f"symlink in input points at oracle plane: {path}")

    # (ii)/(iii) content scan
    checked_files = 0
    checked_lines = 0
    for path in sorted(collector_input.rglob("*")):
        if not path.is_file():
            continue
        checked_files += 1
        rel = path.relative_to(run_dir).as_posix()
        if path.suffix == ".jsonl":
            for line_no, line in enumerate(
                path.read_text(encoding="utf-8", errors="replace").splitlines(), start=1
            ):
                line = line.strip()
                if not line:
                    continue
                checked_lines += 1
                try:
                    obj = json.loads(line)
                except json.JSONDecodeError:
                    violations.append(f"{rel}:{line_no}: non-JSON line in monitor input")
                    continue
                _scan_obj(obj, f"{rel}:{line_no}", violations)
        else:
            text = path.read_text(encoding="utf-8", errors="replace")
            for token in ORACLE_ONLY_SUBSTRINGS:
                if token in text:
                    violations.append(f"{rel}: forbidden oracle substring {token!r}")
            if ORACLE_ID_PATTERN.search(text):
                violations.append(f"{rel}: oracle-generated identifier pattern found")
            try:
                _scan_obj(json.loads(text), rel, violations)
            except json.JSONDecodeError:
                pass

    # oracle files must hash and be non-empty
    oracle_hashes = {}
    for name, fname in ORACLE_FILENAMES.items():
        path = oracle_dir / fname
        if path.is_file():
            oracle_hashes[name] = sha256_file(path)
            if path.stat().st_size == 0:
                violations.append(f"oracle file is empty: {fname}")

    return {
        "schema": SCHEMA["leak_check"],
        "run_id": run_id,
        "passed": not violations,
        "checked_files": checked_files,
        "checked_lines": checked_lines,
        "forbidden_keys_checked": sorted(ORACLE_ONLY_KEYS),
        "forbidden_substrings_checked": list(ORACLE_ONLY_SUBSTRINGS),
        "oracle_files_hashed": oracle_hashes,
        "violations": violations,
        "layout": {
            "collector_input": str(collector_input.relative_to(run_dir)),
            "oracles": str(oracle_dir.relative_to(run_dir)),
            "ground_truth": str(gt_dir.relative_to(run_dir)),
            "disjoint": collector_input.resolve() != oracle_dir.resolve()
            and oracle_dir.resolve() not in collector_input.resolve().parents
            and collector_input.resolve() not in oracle_dir.resolve().parents,
        },
        "allowed_trace_metadata": {
            "g0_dispatch_ref": (
                "protocol trace id in MCP _meta; visible at S1, insufficient for "
                "identity or causality per charter section 2, and absent from the "
                "process-event plane"
            )
        },
        "checked_at_ns": now_ns(),
    }
