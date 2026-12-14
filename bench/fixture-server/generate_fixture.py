#!/usr/bin/env python3
"""Deterministic fixture-corpus hasher (bench-v0-plan §2.3).

Computes the EXPECTED hashes for the generated corpus without ever
committing corpus bytes: page bodies are rendered on the fly by the
fixture server from the shared model in genmodel.py (same module this
script imports — one implementation, no drift).

Usage:
  python3 bench/fixture-server/generate_fixture.py \
      --pages 100000 --hosts 20 --out bench/corpora/fixture100k.expected.json
  python3 bench/fixture-server/generate_fixture.py --pages 200 --hosts 4 \
      --out /tmp/expected.json --self-check

Hash definitions (stable, versioned):
- url_set_sha256: sha256 over the sorted canonical URLs
  (https://fixture.nyx.test/gen/h<h>/<i>), each followed by "\\n".
- content_root_hash: sha256 over the concatenated per-page sha256 hex
  digests (each + "\\n") in index order (host-major, then page index).
"""

from __future__ import annotations

import argparse
import hashlib
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import genmodel  # noqa: E402


def compute_expected(pages: int, hosts: int) -> dict:
    url_hash = hashlib.sha256()
    content_hash = hashlib.sha256()
    urls: list[str] = []
    for h in range(hosts):
        for i in range(genmodel.per_host_len(h, pages, hosts)):
            urls.append(genmodel.canonical_url(h, i))
    for url in sorted(urls):
        url_hash.update(url.encode() + b"\n")
    for h in range(hosts):
        for i in range(genmodel.per_host_len(h, pages, hosts)):
            page_sha = hashlib.sha256(
                genmodel.page_html(h, i, pages, hosts)
            ).hexdigest()
            content_hash.update(page_sha.encode() + b"\n")
    return {
        "version": 1,
        "seed": genmodel.SEED,
        "pages": pages,
        "hosts": hosts,
        "url_set_sha256": url_hash.hexdigest(),
        "content_root_hash": content_hash.hexdigest(),
        "reachable_count": pages,
        "per_host_counts": {
            genmodel.host_label(h): genmodel.per_host_len(h, pages, hosts)
            for h in range(hosts)
        },
    }


def self_check(pages: int, hosts: int) -> bool:
    """Start the fixture server on an ephemeral port and verify a
    sample of pages (first/middle/last per host shape) are
    byte-identical to the model. Only meaningful for the server's
    default shape (100000/20); caller passes those defaults."""
    import http.client
    import subprocess
    import time

    server_py = Path(__file__).resolve().parent / "server.py"
    proc = subprocess.Popen(
        [sys.executable, str(server_py)],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
    )
    try:
        line = proc.stdout.readline().strip() if proc.stdout else ""
        if not line.startswith("NYX_FIXTURE_PORT="):
            print(f"self-check: no port line (got {line!r})", file=sys.stderr)
            return False
        port = int(line.split("=", 1)[1])
        # Health wait (bounded).
        deadline = time.time() + 15
        while time.time() < deadline:
            try:
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
                conn.request("GET", "/__healthz")
                if conn.getresponse().status == 200:
                    conn.close()
                    break
                conn.close()
            except OSError:
                time.sleep(0.1)
        samples = [
            (0, 0),
            (0, 1),
            (hosts - 1, 0),
            (hosts // 2, 123 % max(pages // hosts, 1)),
        ]
        for h, i in samples:
            host_len = genmodel.per_host_len(h, pages, hosts)
            if i >= host_len:
                continue
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            conn.request("GET", f"/gen/{genmodel.host_label(h)}/{i}")
            resp = conn.getresponse()
            body = resp.read()
            conn.close()
            expected = genmodel.page_html(h, i, pages, hosts)
            if resp.status != 200 or body != expected:
                print(
                    f"self-check: MISMATCH h={h} i={i} status={resp.status} "
                    f"bytes={len(body)} expected={len(expected)}",
                    file=sys.stderr,
                )
                return False
        print("self-check: server bytes match generator model")
        return True
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pages", type=int, default=genmodel.DEFAULT_PAGES)
    parser.add_argument("--hosts", type=int, default=genmodel.DEFAULT_HOSTS)
    parser.add_argument("--out", required=True, help="path for expected.json")
    parser.add_argument(
        "--self-check",
        action="store_true",
        help="also verify a running fixture server serves identical bytes (default shape only)",
    )
    args = parser.parse_args()
    if args.pages <= 0 or args.hosts <= 0:
        parser.error("--pages and --hosts must be positive")
    if args.self_check and (
        args.pages != genmodel.DEFAULT_PAGES or args.hosts != genmodel.DEFAULT_HOSTS
    ):
        parser.error(
            "--self-check currently supports only the default 100000/20 shape (server defaults)"
        )
    expected = compute_expected(args.pages, args.hosts)
    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    import json

    out_path.write_text(json.dumps(expected, indent=2, sort_keys=True) + "\n")
    print(f"wrote {out_path}: pages={expected['pages']} hosts={expected['hosts']}")
    print(f"url_set_sha256={expected['url_set_sha256']}")
    print(f"content_root_hash={expected['content_root_hash']}")
    if args.self_check:
        return 0 if self_check(args.pages, args.hosts) else 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
