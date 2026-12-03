import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "tests/e2e",
  timeout: 30_000,
  // Each test launches its own app with its own data directory, so tests can
  // run side by side. GitHub's macOS runners have 3 vCPUs.
  fullyParallel: true,
  workers: process.env.CI ? 3 : undefined,
  reporter: process.env.CI ? [["line"], ["html", { open: "never" }]] : "line",
  use: { trace: "retain-on-failure" },
});
