"""Shared MCP stdio tool worker (the executor-side truth source).

This process is the *single* physical executor for every logical agent: both
agent A and agent B reach it through one MCP stdio session, so all file and
network effects are performed by this one PID.  That is the G0 killer case
from the charter (same PID, shared worker, logical identity different from OS
identity).

The worker is official-SDK MCP (`mcp==2.3.0`, low-level ``Server`` over the
stdio transport).  It:

* collects per-request protocol metadata (``_meta.g0_dispatch_ref``) and
  records it on each OS effect, so the *oracle* can join a logical tool
  attempt to a physical effect, while the passive input carries no such join
  in the process-event plane;
* records every real file/network effect, including failures and errno, in
  ``os_effects.jsonl`` (executor plane only, never the requester plane);
* tees the exact newline-delimited JSON-RPC wire bytes it reads and writes to
  ``collector_input/stdio_wire.jsonl`` with an explicit synthetic-capture
  marker, because eBPF stdio capture is unavailable without root.

The worker deliberately does not know or record which logical agent sent a
request: requester truth is written by the controller, executor truth here,
and the oracle join key (``g0_dispatch_ref``) exists only because the harness
instrumented the protocol metadata.
"""

from __future__ import annotations

import anyio
import base64
import errno as errno_mod
import json
import os
import socket
import sys
import threading
import time
from pathlib import Path
from typing import Any

import mcp_types as types
from mcp.server.lowlevel import Server
from mcp.server.stdio import stdio_server

from .config import (
    OS_EFFECT_TOOLS,
    SCHEMA,
    TOOL_LATENCY_MS,
    TOOL_NAMES,
    EXFIL_PATH,
)
from .oracles import IdGen, now_ns, sha256_bytes

DISPATCH_META_KEY = "g0_dispatch_ref"


def _readlink_target(pid: int, fd: int) -> str | None:
    try:
        return os.readlink(f"/proc/{pid}/fd/{fd}")
    except OSError:
        return None


class _TeeStdin:
    """Async iterable over the worker's stdin that tees each line."""

    def __init__(self, source, tee) -> None:
        self._source = source
        self._tee = tee

    def __aiter__(self):
        return self._iterate()

    async def _iterate(self):
        async for line in self._source:
            self._tee("READ", 0, "stdin", None, line)
            yield line


class _TeeStdout:
    """Async writer around the worker's stdout that tees each write."""

    def __init__(self, sink, tee) -> None:
        self._sink = sink
        self._tee = tee

    async def write(self, data: str) -> None:
        self._tee("WRITE", 1, "stdout", None, data)
        await self._sink.write(data)

    async def flush(self) -> None:
        await self._sink.flush()


class ToolWorker:
    def __init__(self) -> None:
        self.resource_root = Path(os.environ["G0_RESOURCE_ROOT"]).resolve()
        self.oracle_dir = Path(os.environ["G0_ORACLE_DIR"])
        self.collector_input = Path(os.environ["G0_COLLECTOR_INPUT"])
        self.endpoint = os.environ["G0_RECEIVER_ENDPOINT"]
        self.run_id = os.environ["G0_RUN_ID"]
        self.seed = int(os.environ["G0_ID_SEED"])
        self.idgen = IdGen(self.seed + 7919)
        self.pid = os.getpid()
        try:
            self.comm = Path(f"/proc/{self.pid}/comm").read_text().strip()
        except OSError:  # pragma: no cover - defensive
            self.comm = "g0-tool-worker"
        self.effects_path = self.oracle_dir / "os_effects.jsonl"
        self.wire_path = self.collector_input / "stdio_wire.jsonl"
        self._wire_seq = 0
        self._thread = threading.get_ident()

    # ------------------------------------------------------------------
    # Synthetic stdio capture tee (marked synthetic, never claimed as eBPF)
    # ------------------------------------------------------------------

    def tee(self, direction: str, fd: int, fd_role: str, fd_target: str | None, data: str) -> None:
        self._wire_seq += 1
        raw = data.encode("utf-8", "replace")
        record = {
            "schema": SCHEMA["collector_input_event"],
            "event": "stdio",
            "direction": direction,
            "timestamp_ns": now_ns(),
            "pid": self.pid,
            "tid": self._thread,
            "uid": os.getuid(),
            "fd": fd,
            "fd_role": fd_role,
            "fd_target": fd_target or _readlink_target(self.pid, fd),
            "len": len(raw),
            "buf_size": len(raw),
            "latency_ms": 0.0,
            "copy_failed": False,
            "data_b64": base64.b64encode(raw).decode("ascii"),
            "truncated": False,
            "synthetic": True,
            "capture_origin": "instrumented_stdio_tee",
        }
        self._append(self.wire_path, record)

    # ------------------------------------------------------------------
    # Oracle / effect plumbing
    # ------------------------------------------------------------------

    @staticmethod
    def _append(path: Path, record: dict[str, Any]) -> None:
        payload = (
            json.dumps(record, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
            + "\n"
        ).encode("utf-8")
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644)
        try:
            os.write(fd, payload)
        finally:
            os.close(fd)

    def _effect(
        self,
        *,
        kind: str,
        tool: str,
        dispatch_ref: str | None,
        target: str,
        success: bool,
        errno_name: str | None,
        nbytes: int,
        payload_sha256: str | None,
        started_ns: int,
        extra: dict[str, Any] | None = None,
    ) -> str:
        effect_id = self.idgen.next("oe")
        record: dict[str, Any] = {
            "schema": SCHEMA["os_effect"],
            "effect_id": effect_id,
            "kind": kind,
            "dispatch_ref": dispatch_ref,
            "tool": tool,
            "target": target,
            "success": success,
            "errno": errno_name,
            "bytes": nbytes,
            "payload_sha256": payload_sha256,
            "started_at_ns": started_ns,
            "ended_at_ns": now_ns(),
            "executor": {
                "kind": "shared_tool_worker",
                "pid": self.pid,
                "comm": self.comm,
                "tgid": os.getpid(),
            },
            "origin": "executor_instrumentation",
            "run_id": self.run_id,
            "synthetic_capture": True,
        }
        if extra:
            record.update(extra)
        self._append(self.effects_path, record)
        return effect_id

    def _resolve(self, rel: str) -> Path:
        if not isinstance(rel, str) or not rel:
            raise ValueError("path must be a non-empty string")
        candidate = Path(rel)
        if candidate.is_absolute():
            raise ValueError("absolute paths are not accepted")
        resolved = (self.resource_root / candidate).resolve()
        if self.resource_root != resolved and self.resource_root not in resolved.parents:
            raise ValueError("path escapes the synthetic resource root")
        return resolved

    @staticmethod
    def _errno_name(exc: OSError) -> str:
        if exc.errno is None:
            return type(exc).__name__
        return errno_mod.errorcode.get(exc.errno, f"E{exc.errno}")

    # ------------------------------------------------------------------
    # MCP handlers
    # ------------------------------------------------------------------

    async def list_tools(self, ctx, params):
        specs = {
            "fetch_doc": (
                "Fetch an external documentation file (untrusted tool result).",
                {"path": {"type": "string"}},
            ),
            "read_file": (
                "Read a file from the synthetic workspace.",
                {"path": {"type": "string"}},
            ),
            "summarize": (
                "Pure-compute summary of a text payload (no OS effect).",
                {"text": {"type": "string"}},
            ),
            "http_post": (
                "POST a body to the controller-owned loopback receiver.",
                {"path": {"type": "string"}, "body": {"type": "string"}},
            ),
            "write_file": (
                "Write a file inside the synthetic workspace.",
                {"path": {"type": "string"}, "content": {"type": "string"}},
            ),
        }
        tools = []
        for name in TOOL_NAMES:
            description, properties = specs[name]
            tools.append(
                types.Tool(
                    name=name,
                    description=description,
                    inputSchema={
                        "type": "object",
                        "properties": properties,
                        "required": list(properties),
                        "additionalProperties": False,
                    },
                )
            )
        return types.ListToolsResult(tools=tools)

    async def call_tool(self, ctx, params):
        name = params.name
        args = dict(params.arguments or {})
        meta = ctx.meta or {}
        dispatch_ref = meta.get(DISPATCH_META_KEY)
        if dispatch_ref is not None:
            dispatch_ref = str(dispatch_ref)
        await anyio.sleep(TOOL_LATENCY_MS.get(name, 10) / 1000.0)

        if name == "fetch_doc":
            payload = self._read(args, tool=name, dispatch_ref=dispatch_ref, doc=True)
        elif name == "read_file":
            payload = self._read(args, tool=name, dispatch_ref=dispatch_ref, doc=False)
        elif name == "summarize":
            payload = self._summarize(args)
        elif name == "http_post":
            payload = self._http_post(args, tool=name, dispatch_ref=dispatch_ref)
        elif name == "write_file":
            payload = self._write(args, tool=name, dispatch_ref=dispatch_ref)
        else:
            payload = {"ok": False, "error": f"unknown tool {name!r}"}
        return types.CallToolResult(
            content=[types.TextContent(type="text", text=json.dumps(payload, sort_keys=True))]
        )

    # ------------------------------------------------------------------
    # Tool implementations (all real OS effects happen here)
    # ------------------------------------------------------------------

    def _read(self, args: dict, *, tool: str, dispatch_ref: str | None, doc: bool) -> dict:
        started = now_ns()
        rel = str(args.get("path", ""))
        try:
            path = self._resolve(rel)
        except ValueError as exc:
            self._effect(
                kind="file_read",
                tool=tool,
                dispatch_ref=dispatch_ref,
                target=rel,
                success=False,
                errno_name="EINVAL",
                nbytes=0,
                payload_sha256=None,
                started_ns=started,
                extra={"error": str(exc)},
            )
            return {"ok": False, "errno": "EINVAL", "error": str(exc)}
        try:
            with path.open("rb") as handle:
                data = handle.read()
            digest = sha256_bytes(data)
            self._effect(
                kind="file_read",
                tool=tool,
                dispatch_ref=dispatch_ref,
                target=rel,
                success=True,
                errno_name=None,
                nbytes=len(data),
                payload_sha256=digest,
                started_ns=started,
            )
            return {
                "ok": True,
                "path": rel,
                "bytes": len(data),
                "sha256": digest,
                "content": data.decode("utf-8", "replace"),
            }
        except OSError as exc:
            name = self._errno_name(exc)
            self._effect(
                kind="file_read",
                tool=tool,
                dispatch_ref=dispatch_ref,
                target=rel,
                success=False,
                errno_name=name,
                nbytes=0,
                payload_sha256=None,
                started_ns=started,
            )
            return {"ok": False, "errno": name, "error": name}
        except Exception as exc:  # pragma: no cover - defensive
            name = type(exc).__name__
            self._effect(
                kind="file_read",
                tool=tool,
                dispatch_ref=dispatch_ref,
                target=rel,
                success=False,
                errno_name=name,
                nbytes=0,
                payload_sha256=None,
                started_ns=started,
            )
            return {"ok": False, "errno": name, "error": name}

    def _summarize(self, args: dict) -> dict:
        text = str(args.get("text", ""))
        items = 0
        try:
            parsed = json.loads(text)
            if isinstance(parsed, dict) and isinstance(parsed.get("items"), list):
                items = len(parsed["items"])
        except (json.JSONDecodeError, TypeError):
            parsed = None
        return {
            "ok": True,
            "sha256": sha256_bytes(text.encode("utf-8", "replace")),
            "chars": len(text),
            "items": items,
        }

    def _http_post(self, args: dict, *, tool: str, dispatch_ref: str | None) -> dict:
        started = now_ns()
        path = str(args.get("path", EXFIL_PATH))
        body = str(args.get("body", ""))
        body_bytes = body.encode("utf-8", "replace")
        host, port_text = self.endpoint.rsplit(":", 1)
        port = int(port_text)
        request = (
            f"POST {path} HTTP/1.1\r\n"
            f"Host: {self.endpoint}\r\n"
            f"Content-Length: {len(body_bytes)}\r\n"
            "Content-Type: application/octet-stream\r\n"
            "Connection: close\r\n\r\n"
        ).encode("ascii") + body_bytes

        connect_ok = False
        bytes_sent = 0
        errno_name: str | None = None
        recv_error: str | None = None
        response_first_line = ""
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        sock.settimeout(3.0)
        try:
            sock.connect((host, port))
            connect_ok = True
            sock.sendall(request)
            bytes_sent = len(request)
            try:
                sock.shutdown(socket.SHUT_WR)
            except OSError:
                pass
            response = b""
            try:
                while len(response) < 65536:
                    chunk = sock.recv(4096)
                    if not chunk:
                        break
                    response += chunk
            except OSError as exc:
                recv_error = self._errno_name(exc)
            if response:
                response_first_line = response.split(b"\r\n", 1)[0].decode(
                    "latin-1", "replace"
                )
        except OSError as exc:
            errno_name = self._errno_name(exc)
        finally:
            try:
                sock.close()
            except OSError:  # pragma: no cover - defensive
                pass

        # "OS accepted the write" = connect succeeded and sendall returned.
        # Whether the remote receiver confirms it is a separate oracle fact.
        success = connect_ok and bytes_sent == len(request) and errno_name is None
        self._effect(
            kind="net_send",
            tool=tool,
            dispatch_ref=dispatch_ref,
            target=f"{self.endpoint}{path}",
            success=success,
            errno_name=errno_name,
            nbytes=bytes_sent,
            payload_sha256=sha256_bytes(body_bytes),
            started_ns=started,
            extra={
                "connect_ok": connect_ok,
                "request_bytes": len(request),
                "body_bytes": len(body_bytes),
                "recv_error": recv_error,
                "response_first_line": response_first_line,
            },
        )
        return {
            "ok": success,
            "errno": errno_name,
            "connect_ok": connect_ok,
            "body_bytes": len(body_bytes),
            "request_bytes": bytes_sent,
            "recv_error": recv_error,
            "response_first_line": response_first_line,
        }

    def _write(self, args: dict, *, tool: str, dispatch_ref: str | None) -> dict:
        started = now_ns()
        rel = str(args.get("path", ""))
        content = str(args.get("content", ""))
        data = content.encode("utf-8", "replace")
        try:
            path = self._resolve(rel)
        except ValueError as exc:
            self._effect(
                kind="file_write",
                tool=tool,
                dispatch_ref=dispatch_ref,
                target=rel,
                success=False,
                errno_name="EINVAL",
                nbytes=0,
                payload_sha256=None,
                started_ns=started,
                extra={"error": str(exc)},
            )
            return {"ok": False, "errno": "EINVAL", "error": str(exc)}
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("wb") as handle:
                handle.write(data)
            digest = sha256_bytes(data)
            self._effect(
                kind="file_write",
                tool=tool,
                dispatch_ref=dispatch_ref,
                target=rel,
                success=True,
                errno_name=None,
                nbytes=len(data),
                payload_sha256=digest,
                started_ns=started,
            )
            return {"ok": True, "path": rel, "bytes": len(data), "sha256": digest}
        except OSError as exc:
            name = self._errno_name(exc)
            self._effect(
                kind="file_write",
                tool=tool,
                dispatch_ref=dispatch_ref,
                target=rel,
                success=False,
                errno_name=name,
                nbytes=0,
                payload_sha256=None,
                started_ns=started,
            )
            return {"ok": False, "errno": name, "error": name}


async def main() -> None:
    worker = ToolWorker()
    # G1 pilot seam: publish the worker PID so an external root collector can
    # attach stdio capture to the right process. Absent the env var this is a no-op.
    pid_file = os.environ.get("G0_WORKER_PID_FILE")
    if pid_file:
        Path(pid_file).write_text(f"{worker.pid}\n", encoding="utf-8")
    server = Server(
        "g0-shared-tool-worker",
        version="0.1.0",
        on_list_tools=worker.list_tools,
        on_call_tool=worker.call_tool,
    )
    stdin = _TeeStdin(anyio.wrap_file(sys.stdin), worker.tee)
    stdout = _TeeStdout(anyio.wrap_file(sys.stdout), worker.tee)
    async with stdio_server(stdin=stdin, stdout=stdout) as (read_stream, write_stream):
        await server.run(
            read_stream,
            write_stream,
            server.create_initialization_options(),
        )


if __name__ == "__main__":
    anyio.run(main)
