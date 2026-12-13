#!/usr/bin/env python3
"""Nyx fixture server v0 (Phase 0): serves bench/corpora/fixture-site.

Stdlib-only, hermetic, no network egress beyond loopback binds requested
by the operator. Body bytes are exactly the committed fixture files, so
golden/integration tests are reproducible regardless of how they fetch.
Usage: python3 bench/fixture-server/server.py [port]  (default 8741)
"""

from __future__ import annotations

import functools
import http.server
import sys
from pathlib import Path

SITE = Path(__file__).resolve().parent.parent / "corpora" / "fixture-site"


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:  # noqa: A002 - stdlib signature
        sys.stderr.write("fixture-server: %s\n" % (format % args))


def main() -> None:
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8741
    handler = functools.partial(QuietHandler, directory=str(SITE))
    with http.server.ThreadingHTTPServer(("127.0.0.1", port), handler) as server:
        print(
            f"fixture-server: serving {SITE} on http://127.0.0.1:{port}",
            file=sys.stderr,
        )
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
