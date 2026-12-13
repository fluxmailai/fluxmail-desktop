import { isEmailError } from "@fluxmail/core";
import type { z } from "zod";
import { appErrorSchema } from "../shared/contracts";

/**
 * Whether the mail server's reply for one message can't be parsed, so every retry fails the same
 * way. Fluxmail reports it as provider_unavailable with this reason.
 */
export function isMessageUnreadable(error: unknown): boolean {
  return (
    isEmailError(error) &&
    error.code === "provider_unavailable" &&
    error.failure?.reason === "message_unreadable"
  );
}

export function publicErrorPayload(error: unknown): z.infer<typeof appErrorSchema> {
  const unreadable = isMessageUnreadable(error);
  const providerMessage = unreadable
    ? unreadableMessage(isEmailError(error) ? error.data : undefined)
    : isEmailError(error)
      ? emailErrorMessage(error.code)
      : undefined;
  const compatibility = (error as { compatibility?: Record<string, unknown> } | null)
    ?.compatibility;
  const incompatibleMessage = compatibilityMessage(compatibility);
  const rawMessage =
    incompatibleMessage ??
    providerMessage ??
    (error instanceof Error ? error.message : "Fluxmail could not complete that request.");
  const message = rawMessage
    .replace(/(?:token|secret|password|key|code)\s*[=:]\s*\S+/gi, "credential=[hidden]")
    .replace(/https?:\/\/\S+/gi, "the mail provider");
  const rawCode = isEmailError(error) ? error.code : (error as { code?: unknown } | null)?.code;
  const code =
    typeof rawCode === "string" && /^[a-zA-Z][a-zA-Z0-9_]{0,63}$/.test(rawCode)
      ? rawCode.toLowerCase()
      : "desktop_error";
  const retryable =
    !unreadable &&
    ![
      "auth_expired",
      "invalid_request",
      "not_found",
      "entitlement_exceeded",
      "permission_denied",
      "unsupported_capability",
      "incompatible_store",
    ].includes(code);
  const details = compatibility
    ? Object.fromEntries(
        Object.entries(compatibility).filter(
          (entry): entry is [string, string | number | boolean] =>
            ["string", "number", "boolean"].includes(typeof entry[1]),
        ),
      )
    : undefined;
  const payload = appErrorSchema.parse({
    code,
    message,
    retryable,
    ...(details ? { details } : {}),
  });
  return payload;
}

function compatibilityMessage(compatibility?: Record<string, unknown>): string | undefined {
  if (!compatibility) return undefined;
  const storeFormat = compatibility.storeFormat;
  const maximum = compatibility.maximumSupportedFormat;
  const minimum = compatibility.minimumSupportedFormat;
  if (typeof storeFormat !== "number" || typeof maximum !== "number" || typeof minimum !== "number")
    return undefined;
  if (storeFormat > maximum) {
    return `Your Fluxmail data uses format ${storeFormat}, but this version of Fluxmail Desktop supports up to format ${maximum}. Update Fluxmail Desktop to continue. Your data was not changed.`;
  }
  return `Your Fluxmail data uses format ${storeFormat}, but this version of Fluxmail Desktop supports formats ${minimum} through ${maximum}. Use a compatible Fluxmail version to update the shared data, then reopen Desktop. Your data was not changed.`;
}

function unreadableMessage(data?: Record<string, unknown>): string {
  if (data?.draftDeleted === true)
    return "The message wasn't sent, because the mail server sent it back in a form Fluxmail can't read. Trying again won't help.";
  return data?.draftSaved === true
    ? "The draft was saved, but the mail server sent it back in a form Fluxmail can't read. Trying again won't help. Open the draft in the mail provider's own app."
    : "The mail server sent this message in a form Fluxmail can't read. Trying again won't help. Open it in the mail provider's own app.";
}

function emailErrorMessage(code: string): string {
  const messages: Record<string, string> = {
    auth_expired: "Access to this account has expired. Reconnect it in Settings.",
    rate_limited: "The mail provider is busy. Try again in a moment.",
    not_found: "That item is no longer available. Refresh your mailbox.",
    invalid_request:
      "The mail provider couldn't use that request. Check the details and try again.",
    provider_unavailable: "The mail provider is unavailable right now. Try again in a moment.",
    entitlement_exceeded: "Your Fluxmail plan has reached its current limit.",
    permission_denied: "This account does not allow that action.",
    unsupported_capability: "This account does not support that action.",
  };
  return messages[code] ?? "Fluxmail could not complete that request.";
}
