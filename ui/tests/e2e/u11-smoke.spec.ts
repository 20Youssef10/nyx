/**
 * U11 scripted smoke substitute (Batch 7 Step 3).
 *
 * This is the developer-rehearsal/scripted-smoke evidence for the U11
 * flow (form → scheduled crawl → CSV download). Per owner decision D4
 * it is a SUPPORTING substitute only: the U11 exit criterion remains
 * UNMET pending a real non-developer run (docs/phase2/PHASE2.md).
 *
 * Requires: NYX_UI_URL (running `nyx serve` with embedded Studio) and
 * NYX_FIXTURE_URL (bench fixture server origin), wired by ui-e2e.
 */
import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";

const fixture = (process.env.NYX_FIXTURE_URL ?? "").replace(/\/$/, "");

test("U11 smoke: schedule crawl of fixture site, then export CSV", async ({ page }) => {
  expect(fixture, "NYX_FIXTURE_URL is set").toBeTruthy();

  await page.goto("/ui/");
  await expect(page.getByTestId("nav-schedules")).toBeVisible();

  // Schedules → create (developer form path, no terminal).
  await page.getByTestId("nav-schedules").click();
  await page.getByTestId("schedule-op").selectOption("crawl");
  await page.getByTestId("schedule-cron").fill("* * * * *");
  await page.getByTestId("schedule-dataset").fill("u11-ds");
  // Spec JSON now sits in a closed "Advanced" disclosure (progressive
  // disclosure redesign); open it before filling. Test ID unchanged.
  await page.getByTestId("schedule-spec-toggle").click();
  await page.getByTestId("schedule-spec").fill(
    JSON.stringify({ seeds: [`${fixture}/`] }),
  );
  await page.getByTestId("schedule-create").click();
  await expect(page.getByTestId("schedule-row").first()).toBeVisible();

  // serve's scheduler fires within a minute; crawl of the loopback
  // fixture completes under the creator's net:private grant.
  await expect
    .poll(
      async () => {
        const resp = await page.request.get("/v1/jobs?limit=50&op=crawl");
        const body = (await resp.json()) as {
          data: Array<{ state: string }>;
        };
        return (body.data ?? []).some((j) => j.state === "completed");
      },
      { timeout: 180_000, intervals: [2000] },
    )
    .toBe(true);

  // Datasets → open the crawl dataset → export CSV → download.
  await page.getByTestId("nav-datasets").click();
  const row = page.getByTestId("dataset-row").first();
  await expect(row).toBeVisible();
  await row.click();
  await page.getByTestId("dataset-export-format").selectOption("csv");
  const downloadPromise = page.waitForEvent("download", { timeout: 180_000 });
  await page.getByTestId("dataset-export-btn").click();
  const download = await downloadPromise;
  const path = await download.path();
  expect(path, "download produced a file").toBeTruthy();
  const csv = readFileSync(path as string, "utf8");
  // Plain-crawl items carry url+snapshot (payload is extraction-only),
  // so the fixture origin is the exported-corpus marker here.
  expect(csv).toContain(new URL(fixture).host);
  expect(csv.split("\n").filter((l) => l.trim()).length).toBeGreaterThan(1);
});
