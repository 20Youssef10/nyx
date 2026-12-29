/**
 * Batch 5 live-view e2e (Phase 3 Item 5): ticketed WebSocket frames
 * render in Studio, takeover input reaches the page, release
 * restores agent act. Requires NYX_UI_URL + NYX_FIXTURE_URL (ui-e2e
 * job) and a Chromium for the serve session factory (the workflow
 * exports NYX_CHROMIUM_PATH from the Playwright install). If the
 * host genuinely cannot start screencast, the honest degraded path
 * must show instead: configuration_required + screenshot poll —
 * never fake frames.
 */
import { expect, test } from "@playwright/test";

const fixture = (process.env.NYX_FIXTURE_URL ?? "").replace(/\/$/, "");

test("live view: ticketed frames, takeover input, release; or honest degradation", async ({
  page,
}) => {
  expect(fixture, "NYX_FIXTURE_URL is set").toBeTruthy();

  const create = await page.request.post("/v1/sessions", { data: {} });
  test.skip(!create.ok(), "session create unavailable on this host");
  const info = (await create.json()) as { id: string };
  const sid = info.id;
  await page.request.post(`/v1/sessions/${sid}/actions`, {
    data: { actions: [{ type: "navigate", url: `${fixture}/` }] },
  });

  await page.goto("/ui/");
  await page.getByTestId("nav-sessions").click();
  await expect(page.getByTestId("liveview-session-id")).toBeVisible();
  await page.getByTestId("liveview-session-id").fill(sid);
  await page.getByTestId("liveview-connect").click();

  const liveFrame = page.getByTestId("liveview-frame");
  const degraded = page.getByTestId("liveview-config-required");
  const winner = await Promise.race([
    liveFrame
      .waitFor({ state: "visible", timeout: 45_000 })
      .then(() => "live" as const)
      .catch(() => null),
    degraded
      .waitFor({ state: "visible", timeout: 45_000 })
      .then(() => "degraded" as const)
      .catch(() => null),
  ]);
  expect(
    winner,
    `live view neither streamed nor degraded honestly; status: ${await page
      .getByTestId("liveview-status")
      .textContent()}`,
  ).not.toBeNull();

  if (winner === "degraded") {
    await page.getByTestId("liveview-poll").click();
    await expect(liveFrame).toBeVisible({ timeout: 30_000 });
    return;
  }

  // Live: frame count keeps increasing under ack flow control.
  // Screencast only emits on change, so drive a DOM mutation via the
  // session API between polls (the R12 stimulus shape).
  await expect
    .poll(
      async () => {
        await page.request
          .post(`/v1/sessions/${sid}/actions`, {
            data: {
              actions: [
                {
                  type: "evaluate",
                  script:
                    "(()=>{const d=document.createElement('div');d.textContent='mutation';document.body.appendChild(d);return 'ok';})()",
                },
              ],
            },
          })
          .catch(() => undefined);
        const text = (await page.getByTestId("liveview-frame-count").textContent()) ?? "0";
        return Number.parseInt(text.replace(/\D/g, ""), 10) || 0;
      },
      { timeout: 30_000 },
    )
    .toBeGreaterThan(1);

  // Takeover → click input reaches the page (input_result ok).
  await page.getByTestId("liveview-takeover").click();
  await expect(page.getByTestId("liveview-owner")).toContainText("human", {
    timeout: 15_000,
  });
  await liveFrame.click({ position: { x: 12, y: 12 } });
  await expect(page.getByTestId("liveview-input-result")).toContainText("input ok", {
    timeout: 15_000,
  });

  // Release → agent act flows again.
  await page.getByTestId("liveview-release").click();
  await expect(page.getByTestId("liveview-owner")).toContainText("Input owner: agent", {
    timeout: 15_000,
  });
  const act = await page.request.post(`/v1/sessions/${sid}/actions`, {
    data: { actions: [{ type: "navigate", url: `${fixture}/` }] },
  });
  expect(act.ok()).toBeTruthy();
});
