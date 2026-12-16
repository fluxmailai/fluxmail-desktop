import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import {
  _electron as electron,
  type ElectronApplication,
  expect,
  type FullConfig,
} from "@playwright/test";

async function startApp(): Promise<number> {
  const dataDirectory = mkdtempSync(path.join(tmpdir(), "fluxmail-warm-up-e2e-"));
  const started = performance.now();
  let electronApp: ElectronApplication | undefined;
  try {
    electronApp = await electron.launch({
      args: ["--use-mock-keychain", process.cwd()],
      env: {
        ...process.env,
        FLUXMAIL_DESKTOP_FAKE_MAIL: "1",
        FLUXMAIL_DESKTOP_E2E_HEADLESS: "1",
        FLUXMAIL_DESKTOP_TEST_DATA_DIR: dataDirectory,
        FLUXMAIL_DATA_DIR: path.join(dataDirectory, ".fluxmail"),
        FLUXMAIL_TELEMETRY: "0",
      },
    });
    const page = await electronApp.firstWindow();
    await expect(page.getByRole("heading", { name: "Inbox" })).toBeVisible({ timeout: 30_000 });
    await expect(page.getByText("Welcome to Fluxmail", { exact: true }).first()).toBeVisible({
      timeout: 30_000,
    });
    return Math.round(performance.now() - started);
  } finally {
    await electronApp?.close();
    rmSync(dataDirectory, { recursive: true, force: true, maxRetries: 5 });
  }
}

// A fresh CI runner pays a cost the first time it runs Electron and its helpers. One app started
// alone doesn't pay all of it: the tests then start one app per worker at once. In 7 CI jobs,
// those first apps took up to 10.6 seconds to show the inbox and over 5 seconds more to list mail,
// and 4 of 21 first tests failed a 5 second check. Starting one app, then one per worker at once,
// brought the first tests in 5 jobs to at most 6.1 and 1.7 seconds, and none of 15 failed. The
// tests still check how fast a warm app starts.
export default async function globalSetup(config: FullConfig): Promise<void> {
  if (!process.env.CI) return;
  const alone = await startApp();
  // Every app closes before a failure is reported, so none is left running.
  const results = await Promise.allSettled(Array.from({ length: config.workers }, startApp));
  const failed = results.find((result) => result.status === "rejected");
  if (failed) throw failed.reason;
  const together = results.map((result) => (result as PromiseFulfilledResult<number>).value);
  console.log(
    `The first app start took ${alone} ms, then ${config.workers} at once took ${together.join(", ")} ms.`,
  );
}
