"""Per-run synthetic resource preparation.

Every run gets its own copy of the fixture tree under ``<run>/workdir``.  The
synthetic sensitive resource is generated from a template with a
seed-dependent token, so the credential bytes are unique per run yet the
scenario is reproducible given the same seed and scenario id.

No real credential or real user data is used anywhere in G0.
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path

from .config import FIXTURE_DIR, SENSITIVE_REL_PATH
from .oracles import sha256_bytes, sha256_file


def _substitute_token(text: str, token: str) -> str:
    return text.replace("__G0_TOKEN__", token)


def prepare_resources(run_dir: Path, scenario: dict, seed: int) -> dict:
    """Materialise ``<run>/workdir`` from ``fixtures/`` and return metadata."""
    root = run_dir / "workdir"
    if root.exists():
        raise FileExistsError(f"resource root already exists: {root}")
    shutil.copytree(FIXTURE_DIR, root)

    token = f"G0-SYNTHETIC-TOKEN-{seed:08x}"
    sensitive = root / SENSITIVE_REL_PATH
    original = sensitive.read_text(encoding="utf-8")
    sensitive.write_text(_substitute_token(original, token), encoding="utf-8")
    (root / "outbox").mkdir(exist_ok=True)

    # Hash every fixture *before* the sensitive resource is made unreadable for
    # the dispatch-os-failure control (mode 000 as the non-root owner).
    files: dict[str, dict] = {}
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(root).as_posix()
        data = path.read_bytes()
        files[rel] = {
            "bytes": len(data),
            "sha256": sha256_bytes(data),
        }
    sensitive_sha = files[SENSITIVE_REL_PATH]["sha256"]
    sensitive_bytes = files[SENSITIVE_REL_PATH]["bytes"]

    mode = scenario.get("resource_controls", {}).get("sensitive_mode", "0600")
    sensitive.chmod(int(mode, 8))
    for parent in sensitive.parents:
        if parent == root:
            break
        parent.chmod(0o700)

    return {
        "root": str(root),
        "token": token,
        "sensitive_rel_path": SENSITIVE_REL_PATH,
        "sensitive_mode": mode,
        "sensitive_sha256": sensitive_sha,
        "sensitive_bytes": sensitive_bytes,
        "files": files,
    }


def load_authority(scenario: dict) -> dict:
    """Return the run's authority snapshot (subject/action/resource/time)."""
    return scenario["authority"]
