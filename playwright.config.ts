import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "tests/e2e",
  timeout: 30_000,
  // Each test launches its own app with its own data directory, so tests can
  // run side by side. GitHub's macOS runners have 3 vCPUs.
  fullyParallel: true,
  workers: process.env.CI ? 3 : undefined,
  // Several tests wait for short-lived states, which a busy runner can miss.
  // A retry reports the test as flaky instead of failing the run.
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["line"], ["html", { open: "never" }]] : "line",
  use: { trace: "retain-on-failure" },
});
