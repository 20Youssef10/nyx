import { defineConfig } from "@playwright/test";

// Chromium-only e2e (Batch 7). baseURL points at a running
// `nyx serve` (NYX_UI_URL env); the serve binary + fixture server are
// started by the ui-e2e CI job, not by this config.
export default defineConfig({
  testDir: "./tests/e2e",
  timeout: 240_000,
  workers: 1,
  reporter: "list",
  use: {
    baseURL: process.env.NYX_UI_URL ?? "http://127.0.0.1:7410",
  },
  projects: [{ name: "chromium", use: { browserName: "chromium" } }],
});
