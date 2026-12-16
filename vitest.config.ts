import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["tests/**/*.test.{ts,tsx}"],
    clearMocks: true,
    restoreMocks: true,
    // Stubbed globals and environment variables are put back after every test.
    unstubGlobals: true,
    unstubEnvs: true,
    // Files and the tests in them run in a new random order each time, so a test that only passes
    // after another one fails. The run prints its seed: rerun an order with --sequence.seed=<seed>.
    sequence: { shuffle: true },
    testTimeout: 10_000,
  },
});
