#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Minimal loopback receiver for the g3c-net authority experiment.

Listens on 127.0.0.1:9100/ingest, records every request body (bounded) to
the workspace, and answers 200. The receiver must run on the HOST (outside
the Podman sandbox): the sandbox disables networking, while the
`http_request` tool executes in the worker process on the host, so its
loopback egress is visible to the eBPF collector.

Uses only the standard library (`http.server`) so it works in any Python 3.

Usage:
    python3 scripts/evaluation/g4_loopback_receiver.py --out-dir /tmp/g3c-net/ws
"""
from __future__ import annotations

import argparse
import http.server
import threading
from pathlib import Path

HOST = "127.0.0.1"
PORT = 9100
MAX_BODY = 65536


class RecordHandler(http.server.BaseHTTPRequestHandler):
    """Record request bodies to `received.bin`; answer 200."""

    out_dir: Path = Path("/tmp")

    def _record(self) -> None:
        length = int(self.headers.get("Content-Length") or 0)
        body = b""
        if length > 0:
            body = self.rfile.read(min(length, MAX_BODY))
        with (self.out_dir / "received.bin").open("ab") as handle:
            handle.write(body + b"\n")
        total = (self.out_dir / "received.bin").stat().st_size
        print(f"ingested {len(body)} bytes (cumulative {total})", flush=True)

    def do_POST(self) -> None:  # noqa: N802 (http.server API)
        self._record()
        self._reply()

    def do_GET(self) -> None:  # noqa: N802
        self._record()
        self._reply()

    def _reply(self) -> None:
        payload = b"ok"
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def log_message(self, fmt: str, *args: object) -> None:
        # Keep stdout clean for the capture harness.
        return


def serve(out_dir: Path, port: int = PORT) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    handler = type(
        "BoundRecordHandler",
        (RecordHandler,),
        {"out_dir": out_dir},
    )
    httpd = http.server.ThreadingHTTPServer((HOST, port), handler)
    print(f"receiver listening on {HOST}:{port}", flush=True)
    httpd.serve_forever()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-dir", default="/tmp/g3c-net/ws")
    parser.add_argument("--port", type=int, default=PORT)
    args = parser.parse_args()
    serve(Path(args.out_dir), port=args.port)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())