import { describe, expect, it } from "vitest";
import { parseAddressField, replyRecipient } from "../src/shared/addresses";

describe("reply recipients", () => {
  it("uses the sender for an incoming message", () => {
    expect(
      replyRecipient("me@example.com", {
        id: "incoming",
        threadId: "thread",
        accountId: "account",
        from: { name: "Taylor", email: "taylor@example.com" },
        to: [{ email: "me@example.com" }],
        subject: "Hello",
        date: "2026-07-16T12:00:00Z",
        flags: { read: true, starred: false, draft: false },
      }),
    ).toBe("Taylor <taylor@example.com>");
  });

  it("prefers Reply-To addresses over the sender", () => {
    expect(
      replyRecipient("me@example.com", {
        id: "incoming",
        threadId: "thread",
        accountId: "account",
        from: { name: "Automated sender", email: "noreply@example.com" },
        replyTo: [
          { name: "Taylor, Jane", email: "taylor@example.com" },
          { email: "team@example.com" },
        ],
        to: [{ email: "me@example.com" }],
        subject: "Hello",
        date: "2026-07-16T12:00:00Z",
        flags: { read: true, starred: false, draft: false },
      }),
    ).toBe('"Taylor, Jane" <taylor@example.com>, team@example.com');
  });

  it("uses the external recipient when the latest message was sent by the account", () => {
    expect(
      replyRecipient("me@example.com", {
        id: "outgoing",
        threadId: "thread",
        accountId: "account",
        from: { email: "ME@example.com" },
        to: [{ email: "me@example.com" }, { name: "Taylor", email: "taylor@example.com" }],
        subject: "Hello",
        date: "2026-07-16T12:00:00Z",
        flags: { read: true, starred: false, draft: false },
      }),
    ).toBe("Taylor <taylor@example.com>");
  });
});

describe("compose recipient parsing", () => {
  it("reports invalid entries instead of dropping them silently", () => {
    expect(parseAddressField("valid@example.com, not-an-address")).toEqual({
      addresses: [{ email: "valid@example.com" }],
      invalid: true,
    });
  });

  it("uses the same email validation as the desktop contract", () => {
    expect(parseAddressField("valid@example.com, a@b..com")).toEqual({
      addresses: [{ email: "valid@example.com" }],
      invalid: true,
    });
  });

  it("keeps quoted display names containing commas", () => {
    expect(parseAddressField('"Doe, Jane" <jane@example.com>')).toEqual({
      addresses: [{ name: "Doe, Jane", email: "jane@example.com" }],
      invalid: false,
    });
  });
});
