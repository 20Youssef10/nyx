"""Cross-surface SDK leg (Phase 2 hardening, QA item 7).

Crawls the shared fixture spec through the Python SDK against a
live `nyx serve` (spawned by the Rust test), then prints a sorted
{url: sha256(snapshot body)} JSON map as the last stdout line.

Snapshot bodies are read from the local blob store via the SQLite
snapshots table: the SDK/REST surface has no snapshot-download
endpoint, so the test-side hash reads the blob file the SDK-driven
crawl populated (the crawl itself is performed entirely via SDK).
"""

import hashlib
import json
import os
import sqlite3
import sys


def main() -> int:
    sys.path.insert(0, os.environ["NYX_PYTHON_SDK_SRC"])
    from nyx import Nyx

    base = os.environ["NYX_URL"]
    fixture = os.environ["NYX_FIXTURE_URL"].rstrip("/")
    db_path = os.environ["NYX_SDK_DB"]
    blobs_root = os.environ["NYX_SDK_BLOBS"]

    client = Nyx(url=base)
    handle = client.crawl.start(
        [fixture + "/"], max_pages=10, depth=1, dataset="xs-sdk"
    )
    final = handle.wait(timeout=120)
    assert final.get("state") == "completed", f"crawl not completed: {final}"

    items = client.datasets.items("xs-sdk", limit=50)
    rows = items["data"] if isinstance(items, dict) else items

    conn = sqlite3.connect(db_path)
    hashes = {}
    for row in rows:
        url = row["url"]
        snap = row["snapshot_id"]
        found = conn.execute(
            "SELECT blob_relpath FROM snapshots WHERE snapshot_id = ?", (snap,)
        ).fetchone()
        assert found is not None, f"snapshot row missing for {snap}"
        with open(os.path.join(blobs_root, found[0]), "rb") as fh:
            hashes[url] = hashlib.sha256(fh.read()).hexdigest()
    print(json.dumps(hashes, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
