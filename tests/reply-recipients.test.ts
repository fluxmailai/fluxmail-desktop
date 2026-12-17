import { describe, expect, it } from "vitest";
import {
  hasUnsendableReplyRecipient,
  replyRecipients,
  replyTargets,
  shouldOfferReplyAll,
} from "../src/shared/reply-recipients";
import type { MailMessage } from "../src/shared/contracts";

describe("reply recipients", () => {
  it("prefers Reply-To over From", () => {
    expect(replyTargets(message())).toEqual([{ email: "sender@example.com" }]);
    expect(replyTargets(message({ replyTo: [{ email: "support@example.com" }] }))).toEqual([
      { email: "support@example.com" },
    ]);
  });

  it("drops the replying account and duplicates from reply-all recipients", () => {
    const recipients = replyRecipients(
      "me@example.com",
      message({
        to: [{ email: "me@example.com" }, { email: "Sender@example.com" }],
        cc: [{ email: "teammate@example.com" }, { email: "me@example.com" }],
      }),
      true,
    );

    expect(recipients.to).toEqual([{ email: "sender@example.com" }]);
    expect(recipients.cc).toEqual([{ email: "teammate@example.com" }]);
  });

  it("falls back to the original recipients when replying to yourself", () => {
    expect(
      replyRecipients(
        "me@example.com",
        message({ from: { email: "me@example.com" }, to: [{ email: "friend@example.com" }] }),
        false,
      ),
    ).toEqual({ to: [{ email: "friend@example.com" }], cc: [] });
  });

  it("reports header addresses that no provider will accept", () => {
    const truncated = message({
      replyTo: [{ name: "Richard Chu", email: "someone@gmail.c..." }],
    });

    expect(hasUnsendableReplyRecipient("me@example.com", truncated, false)).toBe(true);
    expect(hasUnsendableReplyRecipient("me@example.com", message(), false)).toBe(false);
  });

  it("reports unsendable addresses that only a reply-all would pick up", () => {
    const truncatedCc = message({ cc: [{ email: "teammate@example.c..." }] });

    expect(hasUnsendableReplyRecipient("me@example.com", truncatedCc, false)).toBe(false);
    expect(hasUnsendableReplyRecipient("me@example.com", truncatedCc, true)).toBe(true);
  });

  it("sends a reply-all with no one else to reach to the account, as the engine does", () => {
    expect(
      replyRecipients(
        ["me@example.com", "hello@example.com"],
        message({
          from: { email: "hello@example.com" },
          to: [{ email: "me@example.com" }],
          cc: [{ email: "teammate@example.c..." }],
        }),
        true,
      ),
    ).toEqual({ to: [{ email: "me@example.com" }], cc: [{ email: "teammate@example.c..." }] });
  });
});

describe("offering Reply all", () => {
  const own = ["me@example.com", "hello@example.com"];

  it("offers it when someone else is in To or Cc", () => {
    expect(shouldOfferReplyAll(own, message({ cc: [{ email: "teammate@example.com" }] }))).toBe(
      true,
    );
    expect(
      shouldOfferReplyAll(
        own,
        message({ to: [{ email: "me@example.com" }, { email: "teammate@example.com" }] }),
      ),
    ).toBe(true);
  });

  it("doesn't offer it when Reply already reaches everyone", () => {
    expect(shouldOfferReplyAll(own, message())).toBe(false);
    expect(shouldOfferReplyAll(own, message({ cc: [{ email: "Sender@example.com" }] }))).toBe(
      false,
    );
  });

  it("counts the account's aliases as the account", () => {
    const toAlias = message({ to: [{ email: "Hello@example.com" }] });

    expect(shouldOfferReplyAll(own, toAlias)).toBe(false);
    expect(shouldOfferReplyAll(own, message({ cc: [{ email: "hello@example.com" }] }))).toBe(false);
    // Knowing only the account's own address, the alias looks like someone else.
    expect(shouldOfferReplyAll("me@example.com", toAlias)).toBe(true);
    expect(replyRecipients(own, toAlias, true)).toEqual({
      to: [{ email: "sender@example.com" }],
      cc: [],
    });
  });

  it("offers it on sent mail with only Bcc recipients, where Reply reaches no one", () => {
    const bccOnly = message({ from: { email: "me@example.com" }, to: [] });

    expect(replyRecipients(own, bccOnly, false).to).toEqual([]);
    expect(shouldOfferReplyAll(own, bccOnly)).toBe(true);
  });

  it("offers it on mail the account sent only when it went to more than one person", () => {
    const sent = message({
      from: { email: "hello@example.com" },
      to: [{ email: "a@example.com" }],
    });

    expect(shouldOfferReplyAll(own, sent)).toBe(false);
    expect(shouldOfferReplyAll(own, { ...sent, cc: [{ email: "b@example.com" }] })).toBe(true);
    expect(
      shouldOfferReplyAll(
        own,
        message({ from: { email: "me@example.com" }, to: [{ email: "me@example.com" }] }),
      ),
    ).toBe(false);
  });
});

function message(overrides: Partial<MailMessage> = {}): MailMessage {
  return {
    id: "message-1",
    threadId: "thread-1",
    accountId: "account-1",
    from: { email: "sender@example.com" },
    to: [{ email: "me@example.com" }],
    subject: "Receipt",
    date: "2026-07-16T12:00:00Z",
    flags: { read: true, starred: false, draft: false },
    ...overrides,
  };
}
