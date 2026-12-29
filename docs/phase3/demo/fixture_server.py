#!/usr/bin/env python3
"""Loopback docs fixture server for the Batch 6 demo (stdlib only).

Serves docs/phase3/demo/site/ on an ephemeral 127.0.0.1 port. The first
stdout line is ``NYX_FIXTURE_PORT=<n>`` (readiness signal, same
convention as bench/fixture-server/server.py); poll /__healthz for
health. An optional positional port argument pins the port.
"""

from __future__ import annotations

import http.server
import sys
from pathlib import Path
from urllib.parse import unquote, urlparse

SITE = Path(__file__).resolve().parent / "site"


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "NyxDemoFixture/1.0"

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        sys.stderr.write("demo-fixture: %s\n" % (format % args))

    def _send(self, status: int, body: bytes, content_type: str) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if body:
            self.wfile.write(body)

    def do_GET(self) -> None:  # noqa: N802 (stdlib name)
        parsed = urlparse(self.path)
        path = unquote(parsed.path)
        if path == "/__healthz":
            self._send(200, b"ok", "text/plain")
            return
        if path == "/robots.txt":
            self._send(200, b"User-agent: *\nAllow: /\n", "text/plain")
            return
        rel = "index.html" if path in ("", "/") else path.lstrip("/")
        target = (SITE / rel).resolve()
        try:
            target.relative_to(SITE.resolve())
        except ValueError:
            self._send(404, b"not found", "text/plain")
            return
        if not target.is_file():
            self._send(404, b"not found", "text/plain")
            return
        self._send(200, target.read_bytes(), "text/html; charset=utf-8")


def main() -> None:
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.daemon_threads = True
    actual = server.server_address[1]
    print(f"NYX_FIXTURE_PORT={actual}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
