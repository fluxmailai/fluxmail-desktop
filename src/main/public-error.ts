import { isEmailError } from "@fluxmail/core";
import type { z } from "zod";
import { appErrorSchema } from "../shared/contracts";

export function publicErrorPayload(error: unknown): z.infer<typeof appErrorSchema> {
  const providerMessage = isEmailError(error) ? emailErrorMessage(error.code) : undefined;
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
  const retryable = ![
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

function emailErrorMessage(code: string): string {
  const messages: Record<string, string> = {
    auth_expired: "Gmail access has expired. Reconnect the account in Settings.",
    rate_limited: "Gmail is busy. Try again in a moment.",
    not_found: "That item is no longer available. Refresh your mailbox.",
    invalid_request: "Gmail could not use that request. Check the details and try again.",
    provider_unavailable: "Gmail is unavailable right now. Try again in a moment.",
    entitlement_exceeded: "Your Fluxmail plan has reached its current limit.",
    permission_denied: "This account does not allow that action.",
    unsupported_capability: "This account does not support that action.",
  };
  return messages[code] ?? "Fluxmail could not complete that request.";
}
