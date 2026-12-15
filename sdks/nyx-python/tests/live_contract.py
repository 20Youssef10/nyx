"""Live SDK contract check against a real `nyx serve` + fixture site.

Not part of PR CI unit tests; run by the sdks.yml `live` job
(dispatch/weekly) and manually:

    NYX_URL=http://127.0.0.1:<serve-port> \
    NYX_FIXTURE_URL=http://127.0.0.1:<fixture-port> \
    NYX_BINARY=/path/to/nyx \
    python3 sdks/nyx-python/tests/live_contract.py

Exercises scrape → map → extract → crawl (poll + SSE) → dataset
items → error mapping → async scrape → embedded launcher lifecycle
(when NYX_BINARY is set).
"""

from __future__ import annotations

import asyncio
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from nyx import (
    AsyncNyx,
    Nyx,
    NyxApiError,
    verify_webhook_signature,
    webhook_signature_header,
)


def check(name: str, condition: bool, detail: str = "") -> None:
    status = "ok" if condition else "FAIL"
    print(f"[{status}] {name} {detail}".rstrip())
    if not condition:
        raise AssertionError(f"{name} {detail}")


def main() -> int:
    base = os.environ["NYX_URL"]
    fixture = os.environ["NYX_FIXTURE_URL"].rstrip("/")
    client = Nyx(url=base)
    try:
        check("healthz", client.health())

        page = client.scrape(fixture + "/")
        check(
            "scrape.markdown",
            bool(page.markdown) and "Nyx Fixture Home" in page.markdown,
        )
        check(
            "scrape.snapshot_id",
            page.snapshot_id.startswith("sha256:"),
            page.snapshot_id,
        )

        mapped = client.map(fixture + "/")
        links = mapped.get("links") or []
        check(
            "map.links",
            any("getting-started" in link for link in links),
            str(links[:3]),
        )

        extracted = client.extract(
            fixture + "/",
            schema={
                "type": "object",
                "properties": {"title": {"type": "string", "x-css": "h1"}},
                "required": ["title"],
            },
            strategy="css",
        )
        records = extracted.get("records") or []
        title = (records[0].get("data") or {}).get("title") if records else None
        check(
            "extract.title",
            bool(title) and "Nyx Fixture Home" in str(title),
            repr(title),
        )

        handle = client.crawl.start(
            [fixture + "/"], max_pages=5, depth=1, dataset="live-ds"
        )
        final = handle.wait(timeout=120)
        check(
            "crawl.completed",
            final.get("state") == "completed",
            str(final.get("state")),
        )

        events = list(handle.events())
        check(
            "crawl.events",
            any(e["event"] == "page" for e in events),
            f"{len(events)} events",
        )

        items = client.datasets.items("live-ds", limit=50)
        check(
            "dataset.items",
            any(fixture in (row.get("url") or "") for row in items["data"]),
            f"{len(items['data'])} items",
        )

        try:
            client.jobs.get("job_missing_xyz")
            check("error.not_found", False, "no exception raised")
        except NyxApiError as err:
            check(
                "error.not_found",
                err.code == "not_found" and err.status == 404,
                f"{err.code}/{err.status}",
            )

        payload = b'{"event":"job.completed"}'
        header = webhook_signature_header(payload, "live-contract-secret")
        check(
            "webhook.verify",
            verify_webhook_signature(payload, "live-contract-secret", header),
        )
        check(
            "webhook.reject",
            not verify_webhook_signature(b"x", "live-contract-secret", header),
        )

        async def async_smoke() -> bool:
            async with AsyncNyx(url=base) as aclient:
                apage = await aclient.scrape(fixture + "/")
                return bool(apage.markdown) and "Nyx Fixture Home" in apage.markdown

        check("async.scrape", asyncio.run(async_smoke()))

        if os.environ.get("NYX_BINARY"):
            with Nyx.embedded() as embedded:
                epage = embedded.scrape(fixture + "/")
                check(
                    "embedded.scrape",
                    bool(epage.markdown) and "Nyx Fixture Home" in epage.markdown,
                )
                proc = (
                    embedded._external_server._proc
                    if embedded._external_server
                    else None
                )
                check("embedded.proc_running", proc is not None and proc.poll() is None)
            check(
                "embedded.proc_stopped",
                embedded._external_server is None
                or embedded._external_server._proc is None,
            )
        else:
            print("[skip] embedded.* (NYX_BINARY unset)")
    finally:
        client.close()
    print("live contract: PASS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
