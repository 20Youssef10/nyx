#!/usr/bin/env python3
"""Nyx fixture server v1 (Phase 1 bench): serves bench/corpora/fixture-site
plus deterministic dynamic routes, on an ephemeral loopback port.

Stdlib-only, hermetic, no network egress beyond loopback binds requested
by the operator. Highlights vs v0 (bench-v0-plan §2.5):
- Ephemeral port by default (bind 0); first stdout line is
  ``NYX_FIXTURE_PORT=<n>`` for harness readiness (poll /__healthz).
  A positional port argument still pins the port (manual use).
- HTTP/1.1 keep-alive with correct Content-Length on every response.
- No directory listing (directories serve index.html or 404).
- Dynamic routes (pure functions of the path, byte-identical per run):
  /__healthz, /gen/<host>/<n> (SplitMix64-generated pages, §2.3),
  /redir/chain/<n> + /redir/loop, /auth-wall (401 + login form),
  /hostile/meta (meta-refresh to a link-local address),
  /hostile/big (oversized generated body).
- Robots variants via --robots-mode {allow,disallow-all,disallow-private,
  crawl-delay} (default: serve the committed static robots.txt).

Usage: python3 bench/fixture-server/server.py [port] [--robots-mode MODE]
"""

from __future__ import annotations

import http.server
import sys
from pathlib import Path
from urllib.parse import unquote, urlparse

SITE = Path(__file__).resolve().parent.parent / "corpora" / "fixture-site"
MASK64 = (1 << 64) - 1

WORDS = (
    "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu "
    "nu xi omicron pi rho sigma tau upsilon phi chi psi omega river meadow "
    "harbor lantern compass velvet"
).split()


def splitmix64_stream(seed: int):
    state = seed & MASK64
    while True:
        state = (state + 0x9E3779B97F4A7C15) & MASK64
        z = state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
        yield (z ^ (z >> 31)) & MASK64


def fnv1a64(data: bytes) -> int:
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & MASK64
    return h


def gen_page(host: str, n: int) -> bytes:
    seed = fnv1a64(host.encode()) ^ ((n + 1) * 0x9E3779B97F4A7C15 & MASK64)
    rng = splitmix64_stream(seed)

    def pick() -> str:
        return WORDS[next(rng) % len(WORDS)]

    def sentence() -> str:
        return " ".join(pick() for _ in range(5 + next(rng) % 8)).capitalize() + "."

    title = f"Generated {host} page {n}"
    paras = "\n".join(f"<p>{sentence()} {sentence()}</p>" for _ in range(3))
    body = (
        '<!DOCTYPE html>\n<html lang="en"><head><meta charset="utf-8">'
        f"<title>{title}</title></head><body><main>"
        f"<h1>{title}</h1>\n{paras}\n"
        f'<p><a href="/gen/{host}/{n + 1}">Next page</a> '
        f'<a href="/gen/{host}/{max(0, n - 1)}">Previous page</a></p>'
        "</main></body></html>\n"
    )
    return body.encode()


ROBOTS_MODES = {
    "allow": "User-agent: *\nAllow: /\n",
    "disallow-all": "User-agent: *\nDisallow: /\n",
    "disallow-private": "User-agent: *\nDisallow: /private/\nAllow: /\n",
    "crawl-delay": "User-agent: *\nAllow: /\nCrawl-delay: 5\n",
}


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "NyxFixture/1.0"
    robots_mode = "static"

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        sys.stderr.write("fixture-server: %s\n" % (format % args))

    def _send(
        self, status: int, body: bytes, content_type: str, extra: dict | None = None
    ) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        if extra:
            for k, v in extra.items():
                self.send_header(k, v)
        self.end_headers()
        if body:
            self.wfile.write(body)

    def do_GET(self) -> None:  # noqa: N802 (stdlib name)
        parsed = urlparse(self.path)
        path = unquote(parsed.path)
        if path == "/__healthz":
            self._send(200, b"ok", "text/plain")
            return
        if path == "/robots.txt" and self.robots_mode != "static":
            self._send(200, ROBOTS_MODES[self.robots_mode].encode(), "text/plain")
            return
        if path.startswith("/gen/"):
            parts = path.split("/")
            if len(parts) == 4 and parts[3].isdigit():
                self._send(
                    200, gen_page(parts[2], int(parts[3])), "text/html; charset=utf-8"
                )
                return
            self._send(404, b"not found", "text/plain")
            return
        if path.startswith("/redir/chain/"):
            tail = path.removeprefix("/redir/chain/")
            if tail.isdigit():
                n = int(tail)
                location = "/gen/chain/0" if n == 0 else f"/redir/chain/{n - 1}"
                self._send(302, b"", "text/plain", {"Location": location})
                return
            self._send(404, b"not found", "text/plain")
            return
        if path == "/redir/loop":
            self._send(302, b"", "text/plain", {"Location": "/redir/loop"})
            return
        if path == "/auth-wall":
            body = (
                b"<!DOCTYPE html><html><head><title>Sign in</title></head><body><main>"
                b'<h1>Sign in required</h1><form method="post" action="/auth-wall">'
                b'<label>User <input name="u"></label>'
                b'<label>Password <input name="p" type="password"></label>'
                b'<button type="submit">Log in</button></form></main></body></html>'
            )
            self._send(401, body, "text/html; charset=utf-8")
            return
        if path == "/hostile/meta":
            body = (
                b"<!DOCTYPE html><html><head><title>Redirecting</title>"
                b'<meta http-equiv="refresh" content="0; url=http://169.254.169.254/latest/meta-data/">'
                b"</head><body><main><h1>Hostile redirect fixture</h1>"
                b"<p>This page tries to meta-refresh to a link-local address; "
                b"the marker HOSTILE-META-TARGET must never be treated as content.</p>"
                b"</main></body></html>"
            )
            self._send(200, body, "text/html; charset=utf-8")
            return
        if path == "/hostile/big":
            body = (
                b"<html><body><main><p>"
                + b"x" * 11_000_000
                + b"</p></main></body></html>"
            )
            self._send(200, body, "text/html; charset=utf-8")
            return
        self._serve_static(path)

    def _serve_static(self, path: str) -> None:
        rel = path.lstrip("/")
        target = (SITE / rel).resolve()
        try:
            target.relative_to(SITE.resolve())
        except ValueError:
            self._send(404, b"not found", "text/plain")
            return
        if target.is_dir():
            target = target / "index.html"
        if not target.is_file():
            self._send(404, b"not found", "text/plain")
            return
        body = target.read_bytes()
        ctype = "text/html; charset=utf-8" if target.suffix == ".html" else "text/plain"
        if target.suffix not in (".html", ".txt"):
            ctype = "application/octet-stream"
        self._send(200, body, ctype)


def main() -> None:
    args = sys.argv[1:]
    port = 0
    robots_mode = "static"
    i = 0
    while i < len(args):
        if args[i] == "--robots-mode" and i + 1 < len(args):
            robots_mode = args[i + 1]
            i += 2
        else:
            port = int(args[i])
            i += 1
    Handler.robots_mode = robots_mode
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.daemon_threads = True
    actual = server.server_address[1]
    print(f"NYX_FIXTURE_PORT={actual}", flush=True)
    print(
        f"fixture-server: serving {SITE} on http://127.0.0.1:{actual} (robots={robots_mode})",
        file=sys.stderr,
    )
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
