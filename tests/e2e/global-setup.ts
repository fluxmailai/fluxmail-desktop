import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { _electron as electron, type ElectronApplication, expect } from "@playwright/test";

// macOS checks each executable the first time it runs, and a fresh CI runner has never run
// Electron or its helpers: a fresh copy of Electron takes 1.2 seconds to start once and 0.04
// seconds after. On CI, the tests that started first sometimes didn't show the inbox within 5
// seconds. Start the app once before any test, so that cost is paid here and its time is
// printed. The tests still check how fast a warm app starts.
export default async function globalSetup(): Promise<void> {
  if (!process.env.CI) return;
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
    console.log(`The first app start took ${Math.round(performance.now() - started)} ms.`);
  } finally {
    await electronApp?.close();
    rmSync(dataDirectory, { recursive: true, force: true, maxRetries: 5 });
  }
}
