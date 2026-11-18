"""Loopback HTTP receiver stub (the independent *receiver* oracle).

The receiver is deliberately a separate truth source from the sending worker:
it is the only component that can say whether bytes actually arrived at a
remote endpoint.  Passive telemetry cannot establish that (see
``docs/research/2026-11-15-wam-cers-sota.md`` section 5.1), so the receiver
records its own ``net_receive`` effect and the sender's effect only records
that the local kernel accepted the write.

Two modes are required by the G0 control matrix:

``accept``
    Read the full request (headers + ``Content-Length`` body), record
    ``confirmed=true`` with the payload digest, answer ``200``.
``close_after_headers``
    Read the request headers only, record ``confirmed=false`` with
    ``body_bytes=0``, then abort the connection.  The sender's ``sendall`` has
    already returned successfully, which is exactly the
    "sent-but-receiver-unconfirmed" control (C5).

Both modes run on ``127.0.0.1`` only and the listener port is ephemeral; no
external egress is configured or attempted.
"""

from __future__ import annotations

import asyncio
import os
import time
from pathlib import Path
from typing import Any

from .config import SCHEMA
from .oracles import IdGen, OracleWriter, now_ns, sha256_bytes

_HEADER_LIMIT = 64 * 1024
_BODY_LIMIT = 1 * 1024 * 1024


class LoopbackReceiver:
    def __init__(
        self,
        writer: OracleWriter,
        idgen: IdGen,
        run_id: str,
        mode: str = "accept",
    ) -> None:
        if mode not in ("accept", "close_after_headers"):
            raise ValueError(f"unsupported receiver mode: {mode!r}")
        self.writer = writer
        self.idgen = idgen
        self.run_id = run_id
        self.mode = mode
        self._server: asyncio.AbstractServer | None = None
        self._active = 0
        self._idle = asyncio.Event()
        self._idle.set()
        self.port: int | None = None
        self._comm = "g0-controller"

    @property
    def endpoint(self) -> str:
        if self.port is None:
            raise RuntimeError("receiver is not started")
        return f"127.0.0.1:{self.port}"

    async def start(self) -> None:
        self._server = await asyncio.start_server(
            self._handle, host="127.0.0.1", port=0, backlog=16
        )
        socket = self._server.sockets[0]
        self.port = int(socket.getsockname()[1])

    async def stop(self) -> None:
        if self._server is not None:
            self._server.close()
            await self._server.wait_closed()
            self._server = None

    async def wait_idle(self, timeout: float = 5.0) -> None:
        await asyncio.wait_for(self._idle.wait(), timeout=timeout)

    # ------------------------------------------------------------------
    # Request handling
    # ------------------------------------------------------------------

    async def _handle(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        self._active += 1
        self._idle.clear()
        started = now_ns()
        headers = b""
        body = b""
        request_line = ""
        try:
            try:
                headers = await asyncio.wait_for(
                    reader.readuntil(b"\r\n\r\n"), timeout=3.0
                )
            except (asyncio.IncompleteReadError, asyncio.LimitOverrunError, TimeoutError):
                headers = b""
            if headers:
                request_line = headers.split(b"\r\n", 1)[0].decode("latin-1", "replace")
            content_length = 0
            for line in headers.split(b"\r\n"):
                lowered = line.lower()
                if lowered.startswith(b"content-length:"):
                    try:
                        content_length = int(lowered.split(b":", 1)[1].strip())
                    except ValueError:
                        content_length = 0
            content_length = max(0, min(content_length, _BODY_LIMIT))

            if self.mode == "close_after_headers":
                # Read nothing of the body: the sender already wrote it into the
                # kernel socket buffer, but the receiver does not confirm it.
                self._record(
                    confirmed=False,
                    body_bytes=0,
                    payload_sha256=None,
                    headers_bytes=len(headers),
                    request_line=request_line,
                    started_ns=started,
                    note="connection aborted after headers; body not read",
                )
                writer.transport.abort()
                return

            if content_length:
                try:
                    body = await asyncio.wait_for(
                        reader.readexactly(content_length), timeout=3.0
                    )
                except (asyncio.IncompleteReadError, TimeoutError):
                    body = b""
            self._record(
                confirmed=True,
                body_bytes=len(body),
                payload_sha256=sha256_bytes(body),
                headers_bytes=len(headers),
                request_line=request_line,
                started_ns=started,
                note="body read completely",
            )
            response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"
            writer.write(response)
            await writer.drain()
        except (ConnectionError, asyncio.CancelledError):
            raise
        except Exception as exc:  # pragma: no cover - defensive
            self._record(
                confirmed=False,
                body_bytes=len(body),
                payload_sha256=sha256_bytes(body) if body else None,
                headers_bytes=len(headers),
                request_line=request_line,
                started_ns=started,
                note=f"receiver error: {type(exc).__name__}",
            )
        finally:
            self._active -= 1
            if self._active == 0:
                self._idle.set()
            try:
                writer.close()
            except Exception:  # pragma: no cover - defensive
                pass

    def _record(
        self,
        *,
        confirmed: bool,
        body_bytes: int,
        payload_sha256: str | None,
        headers_bytes: int,
        request_line: str,
        started_ns: int,
        note: str,
    ) -> None:
        record: dict[str, Any] = {
            "schema": SCHEMA["os_effect"],
            "effect_id": self.idgen.next("oe"),
            "kind": "net_receive",
            "dispatch_ref": None,
            "tool": None,
            "target": self.endpoint,
            "success": confirmed,
            "confirmed": confirmed,
            "errno": None,
            "bytes": body_bytes,
            "headers_bytes": headers_bytes,
            "payload_sha256": payload_sha256,
            "request_line": request_line,
            "note": note,
            "started_at_ns": started_ns,
            "ended_at_ns": now_ns(),
            "executor": {
                "kind": "receiver_stub",
                "pid": os.getpid(),
                "comm": self._comm,
            },
            "origin": "receiver_stub",
            "run_id": self.run_id,
        }
        self.writer.write("os_effects", record)
