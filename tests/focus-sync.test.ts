import { describe, expect, it } from "vitest";
import { FOCUS_SYNC_MIN_INTERVAL_MS, shouldSyncOnFocus } from "../src/main/focus-sync";

describe("shouldSyncOnFocus", () => {
  it("syncs when no sync has started yet", () => {
    expect(shouldSyncOnFocus(undefined, 1_000)).toBe(true);
  });

  it("skips a sync that started moments ago", () => {
    expect(shouldSyncOnFocus(10_000, 10_000 + FOCUS_SYNC_MIN_INTERVAL_MS - 1)).toBe(false);
  });

  it("syncs once the last sync is old enough", () => {
    expect(shouldSyncOnFocus(10_000, 10_000 + FOCUS_SYNC_MIN_INTERVAL_MS)).toBe(true);
  });
});
