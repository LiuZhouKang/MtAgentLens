# SPDX-License-Identifier: Apache-2.0 OR MIT
"""ADR-0259: the `capture_scope` field has no consumer.

ADR-0258 added `capture_scope.containerised` to `serve_live_resource`, which serves
`/api/live/{resource}`. The frontend never calls those endpoints — it reads `/api/runs`,
`/api/runs/active`, `/api/runs/{id}/db`, `/graph`, `/alerts`, and the `/api/live/events` SSE
stream. So the field is unconsumed.

The deeper fact: `getRunDb` pulls the whole SQLite file, so the frontend derives every verdict
from the database rather than from REST resources. Adding a response field therefore cannot
reach the UI without changing how the frontend fetches.

What users see is still the static sentence "若该 Agent 使用容器 … 约 11%", which already
answers the original question for the common case.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
API = ROOT / "frontend/lib/api.ts"
ADR = ROOT / "docs" / "adr" / "0259-the-scope-field-has-no-consumer.md"


def _text(path: Path) -> str:
    if not path.is_file():
        raise AssertionError(f"missing file: {path}")
    return path.read_text(encoding="utf-8")


def test_the_frontend_fetches_the_database_not_live_resources() -> None:
    source = _text(API)
    assert "/api/runs/${id}/db" in source
    assert "/api/live/alerts" not in source


def test_adr_records_the_unconsumed_field() -> None:
    text = _text(ADR)
    assert "没有任何前端消费者" in text
    assert "加字段前先确认有消费者" in text


def test_adr_keeps_the_static_note_as_the_shipped_answer() -> None:
    text = _text(ADR)
    assert "若该 Agent 使用容器" in text
    assert "已上线" in text
