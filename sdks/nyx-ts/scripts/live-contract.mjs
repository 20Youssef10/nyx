// Live SDK contract check against a real `nyx serve` + fixture site.
// Run by the sdks.yml `live` job; see tests/live_contract.py (Python)
// for the env contract (NYX_URL, NYX_FIXTURE_URL, optional NYX_BINARY).
import { Nyx, NyxApiError, verifyWebhookSignature, webhookSignatureHeader } from "../dist/index.js";

const base = process.env.NYX_URL;
const fixture = (process.env.NYX_FIXTURE_URL ?? "").replace(/\/$/, "");
if (!base || !fixture) {
  console.error("NYX_URL and NYX_FIXTURE_URL are required");
  process.exit(2);
}

function check(name, condition, detail = "") {
  console.log(`[${condition ? "ok" : "FAIL"}] ${name} ${detail}`.trim());
  if (!condition) throw new Error(`${name} ${detail}`);
}

const nyx = new Nyx({ url: base });

check("healthz", await nyx.health());

const page = await nyx.scrape(`${fixture}/`);
check("scrape.markdown", Boolean(page.markdown) && page.markdown.includes("Nyx Fixture Home"));
check("scrape.snapshot_id", page.snapshot_id.startsWith("sha256:"), page.snapshot_id);

const mapped = await nyx.map(`${fixture}/`);
check("map.links", (mapped.links ?? []).some((l) => l.includes("getting-started")));

const extracted = await nyx.extract({
  url: `${fixture}/`,
  schema: {
    type: "object",
    properties: { title: { type: "string", "x-css": "h1" } },
    required: ["title"],
  },
  strategy: "css",
});
const title = extracted.records?.[0]?.data?.title;
check("extract.title", Boolean(title) && String(title).includes("Nyx Fixture Home"), String(title));

const handle = await nyx.crawl.start([`${fixture}/`], {
  max_pages: 5,
  depth: 1,
  dataset: "live-ds",
});
const final = await handle.wait({ timeoutMs: 120000 });
check("crawl.completed", final.state === "completed", String(final.state));

const events = [];
for await (const ev of handle.events()) events.push(ev);
check("crawl.events", events.some((e) => e.event === "page"), `${events.length} events`);

const items = await nyx.datasets.items("live-ds", { limit: 50 });
check(
  "dataset.items",
  items.data.some((row) => String(row["url"] ?? "").includes(fixture)),
  `${items.data.length} items`,
);

let notFound = false;
try {
  await nyx.jobs.get("job_missing_xyz");
} catch (err) {
  notFound = err instanceof NyxApiError && err.code === "not_found" && err.status === 404;
  check("error.not_found", notFound, `${err.code}/${err.status}`);
}
check("error.not_found", notFound);

const payload = new TextEncoder().encode('{"event":"job.completed"}');
const header = await webhookSignatureHeader(payload, "live-contract-secret");
check("webhook.verify", await verifyWebhookSignature(payload, "live-contract-secret", header));
check("webhook.reject", !(await verifyWebhookSignature(new TextEncoder().encode("x"), "live-contract-secret", header)));

if (process.env.NYX_BINARY) {
  const embedded = await Nyx.embedded();
  try {
    const epage = await embedded.client.scrape(`${fixture}/`);
    check("embedded.scrape", Boolean(epage.markdown) && epage.markdown.includes("Nyx Fixture Home"));
  } finally {
    await embedded.close();
  }
  check("embedded.closed", true);
} else {
  console.log("[skip] embedded.* (NYX_BINARY unset)");
}

console.log("live contract: PASS");
