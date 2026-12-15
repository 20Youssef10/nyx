# Nyx TypeScript SDK (`@nyx-js/sdk`)

Zero-runtime-dependency REST client for `nyx serve` (global `fetch`),
with an embedded `nyx serve` launcher for Node, SSE job-event
streaming, and WebCrypto webhook signature helpers. The SDK never
touches the database directly.

```bash
npm install @nyx-js/sdk   # once published; from the repo:
npm install sdks/nyx-ts
```

## Quick start

```ts
import { Nyx } from "@nyx-js/sdk";

// Embedded local server (Node only; spawns `nyx serve` on a free
// loopback port, isolated temp store unless dbPath is given):
const embedded = await Nyx.embedded();
const nyx = embedded.client;
try {
  const page = await nyx.scrape("https://example.com", { only_main_content: true });
  console.log(page.markdown, page.usage.token_estimate);

  const job = await nyx.crawl.start(["https://example.com/docs"], {
    include: ["/docs/**"], max_pages: 500, dataset: "docs",
  });
  const final = await job.wait({ timeoutMs: 600_000 });
  for await (const ev of job.events()) {
    if (ev.event === "page") console.log(ev.data.url, ev.data.status);
  }

  const items = await nyx.datasets.items("docs", { limit: 100 });
  console.log(items.data.length, items.next_cursor);
} finally {
  await embedded.close();
}

// Remote server:
const remote = new Nyx({ url: "http://team:7410", key: "nyx_..." });
```

## API surface (mirrors the Python SDK)

- Core: `scrape` (returns the generated `ScrapeResult` type), `map`,
  `extract`, `recall`, `health`.
- Jobs: `crawl.start(...)` → `JobHandle` (`status()`, `wait()`,
  `cancel()`, `events()` as `AsyncIterable`); `jobs.get/list/cancel/
  events/wait/artifact`; `scrapeMany` / `extractMany` batch submits;
  `waitForJob`.
- Platform: `datasets.list/get/items/export/reprocess` (+
  `dataset(id)` handle), `monitors.create/list/diffs`,
  `webhooks.create/list/delete`, `schedules.create/list/delete`,
  `principals.list/create/revoke`.
- Errors: §8 bodies map to `NyxApiError` (`code`, `status`, `hint`,
  `op`, `requestId`, `retryable`); `configuration_required` raises
  the distinct `NyxConfigurationRequiredError`. Retryable/transport
  failures retry with bounded backoff + jitter.
- Webhooks: `webhookSignatureHeader(payload, secret)` and
  `verifyWebhookSignature(payload, secret, header)` (async,
  WebCrypto HMAC-SHA256, `sha256=<hex>`).
- Generated wire types are re-exported from `./schema`
  (`ScrapeResult`, `JobStatus`, …). Runtime return values are the
  parsed JSON typed by those schemas.

Known gap (honest): `schedules`, `principals`, and `recall` target
the api-spec §3.5 REST paths, which the current `nyx serve` router
does not yet expose (MCP/CLI only today); calls surface
`NyxApiError(not_found)` until those routes land.

## Embedded launcher semantics

`Nyx.embedded({ dbPath?, port? })` spawns `nyx serve --addr
127.0.0.1:<port>` with `NYX_DB` set to the chosen store (fresh temp
dir by default), picks a free loopback port when `port` is 0/omitted
(bind-0-then-release; the inherent race is documented), waits up to
30 s for `/healthz` (stderr tail included in the error on failure),
and on `close()` terminates **only the spawned child** (SIGTERM →
SIGKILL). Loopback binds run in implicit-owner mode, so no API key
is needed. Node builtins (`node:child_process` etc.) are imported
dynamically inside the launcher only, so browser bundlers never
resolve them at import time; remote mode never touches a binary.

## Binary discovery (locked, no bundling in v1)

`NYX_BINARY` env var wins, else `nyx` on PATH, else remote-only.
**No binary is bundled into the npm artefact in v1** — if no binary
is found where one is needed, the launcher fails loudly naming
`NYX_BINARY`/PATH.

## Tests

```bash
npm install
npm run typecheck
npm test            # build + node:test unit tests (loopback stub server)
# Live contract (needs a running serve + fixture site; see file header):
NYX_URL=http://127.0.0.1:7410 NYX_FIXTURE_URL=http://127.0.0.1:8000 \
  node scripts/live-contract.mjs
```

**Publication name:** `@nyx-js/sdk` under the owner's `nyx-js` npm
org (decided 13 Dec 2026). The package stays `private` until the
pre-publication trademark clearance gate
(`docs/phase0/publishing-names.md`).
