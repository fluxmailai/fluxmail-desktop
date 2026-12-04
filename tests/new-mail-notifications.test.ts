import { describe, expect, it } from "vitest";
import { shouldNotifyNewMail } from "../src/main/new-mail-notifications";

describe("shouldNotifyNewMail", () => {
  it("notifies when the window is not in front", () => {
    for (const state of ["active", "idle", "locked", "unknown"] as const)
      expect(shouldNotifyNewMail(false, state)).toBe(true);
  });

  it("stays quiet while the user has the window in front", () => {
    expect(shouldNotifyNewMail(true, "active")).toBe(false);
    expect(shouldNotifyNewMail(true, "unknown")).toBe(false);
  });

  it("notifies when the focused window is on a locked or idle computer", () => {
    expect(shouldNotifyNewMail(true, "locked")).toBe(true);
    expect(shouldNotifyNewMail(true, "idle")).toBe(true);
  });
});
