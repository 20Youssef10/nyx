# Nyx Python SDK (`nyx-py`)

Sync (`Nyx`) and async (`AsyncNyx`) REST clients for `nyx serve`, an
embedded launcher that spawns a local `nyx serve`, SSE job-event
streaming, and webhook signature helpers. The SDK never touches the
database directly; everything goes through REST.

```bash
pip install nyx-py        # once published; from the repo:
pip install sdks/nyx-python
```

## Quick start

```python
from nyx import Nyx

# Embedded local server (spawns `nyx serve` on a free loopback port,
# isolated temp store unless db_path is given; killed on exit):
with Nyx.embedded() as nyx:
    page = nyx.scrape("https://example.com", only_main_content=True)
    print(page.markdown, page.usage.token_estimate)

    job = nyx.crawl.start(
        ["https://example.com/docs"], include=["/docs/**"],
        max_pages=500, dataset="docs",
    )
    final = job.wait(timeout=600)
    for ev in job.events():
        if ev["event"] == "page":
            print(ev["data"]["url"], ev["data"]["status"])

    page_items = nyx.datasets.items("docs", limit=100)
    print(len(page_items["data"]), page_items["next_cursor"])

# Remote server:
nyx = Nyx(url="http://team:7410", key="nyx_...")
page = nyx.scrape("https://example.com")
```

Async mirror (`AsyncNyx`, `async with`, `async for ev in job.events()`):

```python
import asyncio
from nyx import AsyncNyx

async def main() -> None:
    async with AsyncNyx.embedded() as nyx:
        page = await nyx.scrape("https://example.com")
        job = await nyx.crawl.start(["https://example.com"])
        async for ev in job.events():
            print(ev["event"])

asyncio.run(main())
```

## API surface

- Core: `scrape` (returns the generated `ScrapeResult` dataclass),
  `map`, `extract`, `recall`, `health`.
- Jobs: `crawl.start(...)` → handle with `status()`, `wait()`,
  `cancel()`, `events()`; `jobs.get/list/cancel/events/wait/artifact`;
  `scrape_many` / `extract_many` batch submits (optional `wait=True`
  polls to a terminal state); `wait_for_job`.
- Platform: `datasets.list/get/items/export/reprocess` (+
  `dataset(id)` handle), `monitors.create/list/diffs`,
  `webhooks.create/list/delete`, `schedules.create/list/delete`,
  `principals.list/create/revoke`.
- Errors: §8 bodies map to `NyxApiError` (`code`, `message`, `hint`,
  `status`, `op`, `request_id`, `retryable`);
  `configuration_required` raises the distinct
  `NyxConfigurationRequiredError`. Retryable/transport failures are
  retried with bounded backoff + jitter (constructor-tunable).
- Webhooks: `webhook_signature_header(payload, secret)` builds
  `sha256=<hex>`; `verify_webhook_signature(payload, secret, header)`
  verifies timing-safely.

Return-shape decision: `scrape()` returns the generated
`ScrapeResult` dataclass; all other operations return plain decoded
JSON (dicts/lists). Job submissions return handles.

Known gap (honest): `schedules`, `principals`, and `recall` target
the api-spec §3.5 REST paths, which the current `nyx serve` router
does not yet expose (they exist on MCP/CLI today); calls surface the
server's 404 as `NyxApiError(not_found)` until those routes land.

## Embedded launcher semantics

`Nyx.embedded(db_path=None, port=0)` (and bare `Nyx()`/`AsyncNyx()`
with no URL, which auto-start on first use or context entry) spawns
`nyx serve --addr 127.0.0.1:<port>` with `NYX_DB` set to the chosen
store (a fresh temp dir when `db_path` is omitted), picks a free
loopback port when `port=0` (bind-0-then-release; the inherent race
is documented), waits up to 30 s for `/healthz` (stderr tail is
included in the error on failure), and on exit terminates **only
the child it spawned** (SIGTERM → SIGKILL). Loopback binds run in
implicit-owner mode, so no API key is needed; remote mode
(`Nyx(url=, key=)`) never touches a local binary.

## Binary discovery (locked, no bundling in v1)

`NYX_BINARY` env var wins, else `nyx` on PATH, else remote-only.
**No binary is bundled into the PyPI artefact in v1** — if no binary
is found where one is needed, the launcher fails loudly naming
`NYX_BINARY`/PATH.

## Tests

```bash
PYTHONPATH=sdks/nyx-python/src python3 -m unittest discover -s sdks/nyx-python/tests
# Live contract (needs a running serve + fixture site; see file header):
NYX_URL=http://127.0.0.1:7410 NYX_FIXTURE_URL=http://127.0.0.1:8000 \
  python3 sdks/nyx-python/tests/live_contract.py
```

**Publication name:** `nyx-py` (decided 13 Dec 2026; import name stays
`nyx`). The bare PyPI name `nyx` is taken by an unrelated package.
Do not publish before the pre-publication trademark clearance gate
(`docs/phase0/publishing-names.md`).
