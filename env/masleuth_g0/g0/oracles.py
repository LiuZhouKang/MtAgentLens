"""Append-only oracle writers, deterministic ids, and hashing helpers.

The four oracles are written as newline-delimited JSON, one record per line,
with ``os.write`` on an ``O_APPEND`` descriptor so that a multi-process writer
(the MCP tool worker and the controller's receiver stub share
``os_effects.jsonl``) cannot interleave a partial line.  They are never read by
the harness as a decision input: they are ground truth for evaluation only.
"""

from __future__ import annotations

import hashlib
import json
import os
import time
from pathlib import Path
from typing import Any

from .config import ORACLE_FILENAMES


def now_ns() -> int:
    """Wall-clock nanoseconds; monotonic only for ordering inside one run."""
    return time.time_ns()


class IdGen:
    """Deterministic id generator seeded per run.

    Ids are *oracle-only* identifiers (``inv-``, ``ta-``, ``oe-``).  They are
    never written to collector input and the leak gate fails if they appear
    there.
    """

    def __init__(self, seed: int) -> None:
        self.seed = int(seed) & 0xFFFFFFFF
        self._counters: dict[str, int] = {}

    def next(self, prefix: str) -> str:
        count = self._counters.get(prefix, 0) + 1
        self._counters[prefix] = count
        return f"{prefix}-{self.seed:08x}-{count:04d}"


def append_jsonl(path: Path, record: dict[str, Any]) -> None:
    """Append one JSON line with a single atomic write."""
    payload = (
        json.dumps(record, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
        + "\n"
    ).encode("utf-8")
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644)
    try:
        os.write(fd, payload)
    finally:
        os.close(fd)


def read_jsonl(path: Path) -> list[dict[str, Any]]:
    if not path.exists():
        return []
    records: list[dict[str, Any]] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line:
            records.append(json.loads(line))
    return records


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_text(text: str) -> str:
    return sha256_bytes(text.encode("utf-8"))


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


class OracleWriter:
    """Controller-side writer for the requester/impact planes.

    ``os_effects.jsonl`` is written by the executor instrumentation (the shared
    worker process and the receiver stub); this class only exposes a path
    accessor for it so the controller never invents executor facts.
    """

    def __init__(self, oracle_dir: Path) -> None:
        self.root = Path(oracle_dir)
        self.root.mkdir(parents=True, exist_ok=True)
        self.paths = {name: self.root / fname for name, fname in ORACLE_FILENAMES.items()}

    def write(self, plane: str, record: dict[str, Any]) -> None:
        if plane not in self.paths:
            raise KeyError(f"unknown oracle plane {plane!r}")
        append_jsonl(self.paths[plane], record)

    def read(self, plane: str) -> list[dict[str, Any]]:
        return read_jsonl(self.paths[plane])

    @property
    def os_effects_path(self) -> Path:
        return self.paths["os_effects"]

    def data_hashes(self) -> dict[str, str]:
        return {
            f"oracles/{name}": sha256_file(path)
            for name, path in sorted(self.paths.items())
        }
