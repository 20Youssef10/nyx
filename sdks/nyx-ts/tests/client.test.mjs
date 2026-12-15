// Batch 6 TypeScript SDK unit tests: loopback stub REST server
// (node:http) + node:test. No external network.
import { createServer } from "node:http";
import { createHmac } from "node:crypto";
import { test, before, after } from "node:test";
import assert from "node:assert/strict";

import {
  Nyx,
  NyxApiError,
  NyxConfigurationRequiredError,
  NyxNotConfiguredError,
  findBinary,
  verifyWebhookSignature,
  webhookSignatureHeader,
} from "../dist/index.js";

const SCRAPE_JSON = {
  url: "https://example.com/",
  final_url: "https://example.com/",
  snapshot_id: "sha256:abc",
  status: 200,
  markdown: "# Example\n",
  metadata: { title: "Example" },
  usage: {
    requests: 1, retries: 0, bytes_in: 10, duration_ms: 5,
    markdown_chars: 10, token_estimate: 3, render: false,
  },
  source_trust: "untrusted_web_content",
};

let server;
let base;
const seen = { auth: null, scrapeBody: null, scrapeCalls: 0 };

function errorBody(code, message, status, extra = {}) {
  return { error: { code, message, status, retryable: false, ...extra } };
}

before(async () => {
  server = createServer((req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    const sendJson = (status, obj) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(obj));
    };
    if (url.pathname === "/v1/scrape" && req.method === "POST") {
      let body = "";
      req.on("data", (c) => (body += c));
      req.on("end", () => {
        seen.auth = req.headers["authorization"] ?? null;
        seen.scrapeBody = JSON.parse(body || "{}");
        seen.scrapeCalls += 1;
        if (seen.scrapeCalls < 3 && url.searchParams.has("flaky")) {
          sendJson(503, errorBody("storage_busy", "busy", 503, { retryable: true }));
          return;
        }
        sendJson(200, SCRAPE_JSON);
      });
      return;
    }
    if (url.pathname === "/v1/scrape-config") {
      sendJson(503, errorBody("configuration_required", "answer is not configured", 503));
      return;
    }
    if (url.pathname === "/v1/jobs/missing" && req.method === "GET") {
      sendJson(404, errorBody("not_found", "job not found", 404, { hint: "check the id", op: "job.get", request_id: "req_1" }));
      return;
    }
    if (url.pathname === "/v1/jobs/job_1/events") {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.end(
        ": heartbeat\n" +
          "event: page\n" +
          'data: {"url":"https://example.com/","status":200}\n\n' +
          "event: job.completed\n" +
          'data: {"job_id":"job_1","state":"completed","pages":1}\n\n',
      );
      return;
    }
    sendJson(404, errorBody("not_found", "unknown stub route", 404));
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  base = `http://127.0.0.1:${server.address().port}`;
});

after(async () => {
  await new Promise((resolve) => server.close(resolve));
});

test("scrape returns parsed result and sends auth header", async () => {
  const nyx = new Nyx({ url: base, key: "nyx_deadbeef" });
  const page = await nyx.scrape("https://example.com/", { only_main_content: true });
  assert.equal(page.markdown, "# Example\n");
  assert.equal(page.snapshot_id, "sha256:abc");
  assert.equal(page.metadata.title, "Example");
  assert.equal(seen.auth, "Bearer nyx_deadbeef");
  assert.equal(seen.scrapeBody.url, "https://example.com/");
  assert.equal(seen.scrapeBody.only_main_content, true);
});

test("error mapping carries §8 fields", async () => {
  const nyx = new Nyx({ url: base });
  await assert.rejects(nyx.jobs.get("missing"), (err) => {
    assert.ok(err instanceof NyxApiError);
    assert.equal(err.code, "not_found");
    assert.equal(err.status, 404);
    assert.equal(err.hint, "check the id");
    assert.equal(err.op, "job.get");
    assert.equal(err.requestId, "req_1");
    assert.equal(err.isConfigurationRequired, false);
    return true;
  });
});

test("configuration_required surfaces distinctly", async () => {
  const nyx = new Nyx({
    url: base,
    fetchFn: async (url, init) =>
      fetch(String(url).replace("/v1/jobs/missing", "/v1/scrape-config"), init),
  });
  await assert.rejects(nyx.jobs.get("missing"), (err) => {
    assert.ok(err instanceof NyxConfigurationRequiredError);
    assert.equal(err.isConfigurationRequired, true);
    assert.equal(err.status, 503);
    return true;
  });
});

test("retry then success", async () => {
  seen.scrapeCalls = 0;
  const nyx = new Nyx({
    url: base,
    retryBackoffMs: 1,
    fetchFn: async (url, init) =>
      fetch(String(url) + (String(url).includes("?") ? "&" : "?") + "flaky=1", init),
  });
  const page = await nyx.scrape("https://example.com/");
  assert.equal(page.status, 200);
  assert.equal(seen.scrapeCalls, 3);
});

test("SSE job events stream parses frames", async () => {
  const nyx = new Nyx({ url: base });
  const events = [];
  for await (const ev of nyx.jobs.events("job_1")) {
    events.push(ev);
  }
  assert.deepEqual(events.map((e) => e.event), ["page", "job.completed"]);
  assert.equal(events[0].data.status, 200);
});

test("webhook signature vectors", async () => {
  const payload = Buffer.from('{"event":"job.completed"}');
  const secret = "s3cret-key-for-tests";
  const expected = createHmac("sha256", secret).update(payload).digest("hex");
  assert.equal(await webhookSignatureHeader(payload, secret), `sha256=${expected}`);
  assert.equal(await verifyWebhookSignature(payload, secret, `sha256=${expected}`), true);
  assert.equal(await verifyWebhookSignature(payload, secret, expected), true);
  assert.equal(await verifyWebhookSignature(payload, secret, `sha256=${"0".repeat(64)}`), false);
  assert.equal(await verifyWebhookSignature(Buffer.from("tampered"), secret, `sha256=${expected}`), false);
});

test("embedded with missing binary fails loudly (no crash)", async () => {
  await assert.rejects(
    Nyx.embedded({ env: { NYX_BINARY: "/nonexistent/nyx-xyz-bin" } }),
    (err) => err instanceof NyxNotConfiguredError && /NYX_BINARY|failed to spawn|did not become healthy/.test(err.message),
  );
});

test("findBinary env override wins", () => {
  assert.equal(findBinary({ NYX_BINARY: "/opt/nyx" }), "/opt/nyx");
  assert.equal(findBinary({}), "nyx");
});
