# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0258: the container judgement moved to the backend.

ADR-0257 proposed letting operators extend the marker list through an environment variable,
following ADR-0185. The premise does not hold: the frontend is browser code and never reads
`process.env` (there is no `NEXT_PUBLIC_*` usage), while ADR-0185's extension point is a
collector-process variable. So the judgement moved to where the process list lives.

`rule_engine::is_containerised` and `PersistenceReader::get_process_comms` answer it, and the
live-resource API exposes `capture_scope.containerised` — `null` meaning "could not tell",
never "not containerised".

The frontend's own `isContainerised` is now a duplicate of the backend one: the same mistake
ADR-0240 recorded, in the opposite order (frontend first, backend second).
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RULES = ROOT / "collector/src/responsibility/classification/rule_engine.rs"
READER = ROOT / "collector/src/responsibility/persistence/reader.rs"
WEB = ROOT / "collector/src/server/web.rs"
FE = ROOT / "frontend/lib/capture-scope.ts"
ADR = ROOT / "docs" / "adr" / "0258-the-container-judgement-moved-to-the-backend.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_backend_judgement_exists() -> None:
    source = _text(RULES)
    assert "pub fn is_containerised" in source
    assert "CONTAINER_MARKERS" in source


def test_the_reader_exposes_process_comms() -> None:
    assert "pub fn get_process_comms" in _text(READER)


def test_the_api_exposes_the_scope() -> None:
    source = _text(WEB)
    assert '"capture_scope"' in source
    assert '"containerised": containerised' in source


def test_the_duplicate_is_recorded_as_pending() -> None:
    """The frontend copy still exists; the ADR names it as a duplicate to remove."""
    assert "export function isContainerised" in _text(FE)
    text = _text(ADR)
    assert "重复实现" in text
    assert "先接入 API，再删除前端版" in text
