import { EmailError } from "@fluxmail/core";
import { describe, expect, it } from "vitest";
import { publicErrorPayload } from "../src/main/public-error";

describe("publicErrorPayload", () => {
  it("says a message the server sent back unreadable won't load on a retry", () => {
    const payload = publicErrorPayload(
      new EmailError("provider_unavailable", "Invalid FETCH reply.", undefined, {
        reason: "message_unreadable",
      }),
    );
    expect(payload).toMatchObject({ code: "provider_unavailable", retryable: false });
    expect(payload.message).toBe(
      "The mail server sent this message in a form Fluxmail can't read. Trying again won't help. Open it in the mail provider's own app.",
    );
  });

  it("says when the unreadable message was a draft that was saved", () => {
    const payload = publicErrorPayload(
      new EmailError(
        "provider_unavailable",
        "Invalid FETCH reply.",
        { draftSaved: true, draftId: "draft-1" },
        { reason: "message_unreadable" },
      ),
    );
    expect(payload.retryable).toBe(false);
    expect(payload.message).toMatch(/^The draft was saved/);
  });

  it("says a send whose unreadable draft was removed wasn't sent", () => {
    const payload = publicErrorPayload(
      new EmailError(
        "provider_unavailable",
        "Invalid FETCH reply.",
        { draftSaved: false, draftDeleted: true },
        { reason: "message_unreadable" },
      ),
    );
    expect(payload.retryable).toBe(false);
    expect(payload.message).toMatch(/^The message wasn't sent/);
    expect(payload.message).not.toMatch(/provider's own app/);
  });

  it("keeps other outages retryable", () => {
    const payload = publicErrorPayload(
      new EmailError("provider_unavailable", "Timed out.", undefined, {
        reason: "request_timeout",
      }),
    );
    expect(payload).toMatchObject({ code: "provider_unavailable", retryable: true });
  });
});
