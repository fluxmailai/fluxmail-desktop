import { describe, expect, it } from "vitest";
import { newMailNotification, shouldNotifyNewMail } from "../src/main/new-mail-notifications";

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

describe("newMailNotification", () => {
  const account = "john@acme.example.com";

  it("names the sender and subject of one message", () => {
    expect(
      newMailNotification(
        [{ from: { name: "Lena Ortiz", email: "lena@example.com" }, subject: "Brand refresh" }],
        account,
      ),
    ).toEqual({ title: "Lena Ortiz", body: "Brand refresh" });
    expect(
      newMailNotification([{ from: { email: "lena@example.com" }, subject: "" }], account),
    ).toEqual({ title: "lena@example.com", body: "(no subject)" });
    expect(newMailNotification([{ subject: "Hi" }], account)).toEqual({
      title: account,
      body: "Hi",
    });
  });

  it("counts several messages", () => {
    expect(newMailNotification([{ subject: "One" }, { subject: "Two" }], account)).toEqual({
      title: "2 new messages",
      body: `New mail in ${account}`,
    });
  });
});
