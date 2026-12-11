import type { MailMessage, SendAsIdentity } from "./contracts";

/**
 * The address the engine sends from when the composer names none: a reply goes out from the
 * identity the original was sent to, and anything else from the primary address.
 */
export function defaultSender(
  identities: SendAsIdentity[] | undefined,
  replyTo?: MailMessage,
): SendAsIdentity | undefined {
  if (!identities?.length) return undefined;
  if (replyTo) {
    const byEmail = new Map(
      identities.map((identity) => [identity.email.toLowerCase(), identity] as const),
    );
    for (const address of [
      ...(replyTo.from ? [replyTo.from] : []),
      ...replyTo.to,
      ...(replyTo.cc ?? []),
    ]) {
      const match = byEmail.get(address.email.toLowerCase());
      if (match) return match;
    }
  }
  return identities.find((identity) => identity.isPrimary) ?? identities[0];
}
