import { addressSchema, type MailMessage, type ReceivedAddress } from "./contracts";

/** A reply targets Reply-To when the header carries one, otherwise From. */
export function replyTargets(message: Pick<MailMessage, "from" | "replyTo">): ReceivedAddress[] {
  return message.replyTo?.length ? message.replyTo : message.from ? [message.from] : [];
}

/**
 * Reply recipients, mirroring how the engine derives them from the original message when a
 * reply is sent without explicit ones: the reply targets, plus the original To and Cc for a
 * reply-all, minus the replying account. `ownAddresses` is the account's address, or every
 * address it sends as with the account's own first, so a reply-all leaves out the account's
 * aliases too. A reply-all with no one else to reach goes to the account, as the engine's does.
 */
export function replyRecipients(
  ownAddresses: string | readonly string[],
  message: MailMessage,
  replyAll: boolean,
): { to: ReceivedAddress[]; cc: ReceivedAddress[] } {
  const own = (typeof ownAddresses === "string" ? [ownAddresses] : ownAddresses).map((email) => ({
    email,
  }));
  const isOwn = (address: ReceivedAddress) => own.some((mine) => sameAddress(address, mine));
  const targets = replyTargets(message);
  if (!replyAll) {
    const to = dedupe(targets).filter((address) => !isOwn(address));
    // Replying to yourself, as in a note in Sent: fall back to who the message went to.
    return { to: to.length ? to : dedupe(message.to), cc: [] };
  }
  const to = dedupe([...targets, ...message.to]).filter((address) => !isOwn(address));
  const cc = dedupe(message.cc ?? []).filter(
    (address) => !isOwn(address) && !to.some((recipient) => sameAddress(recipient, address)),
  );
  return { to: to.length || !own[0] ? to : [own[0]], cc };
}

/**
 * Received headers carry addresses no provider will accept, such as the truncated
 * "someone@gmail.c..." in a PayPal receipt. Replying to those messages has to name its
 * recipients explicitly so the sender can correct the address first.
 */
export function hasUnsendableReplyRecipient(
  ownAddresses: string | readonly string[],
  message: MailMessage,
  replyAll: boolean,
): boolean {
  const { to, cc } = replyRecipients(ownAddresses, message, replyAll);
  return [...to, ...cc].some((address) => !addressSchema.safeParse(address).success);
}

function dedupe(addresses: ReceivedAddress[]): ReceivedAddress[] {
  const unique: ReceivedAddress[] = [];
  for (const address of addresses)
    if (address.email && !unique.some((other) => sameAddress(other, address))) unique.push(address);
  return unique;
}

function sameAddress(left: ReceivedAddress, right: ReceivedAddress): boolean {
  return left.email.trim().toLowerCase() === right.email.trim().toLowerCase();
}

/**
 * True when Reply all would reach someone Reply would not. A message sent to one of the
 * account's aliases has no one more to reach, so pass every address the account sends as. The
 * account itself counts only when Reply reaches no one, as on sent mail with only Bcc
 * recipients, where Reply all still goes to the account.
 */
export function shouldOfferReplyAll(
  ownAddresses: string | readonly string[],
  message: MailMessage,
): boolean {
  const own = typeof ownAddresses === "string" ? [ownAddresses] : ownAddresses;
  const reply = replyRecipients(own, message, false).to;
  const { to, cc } = replyRecipients(own, message, true);
  return [...to, ...cc].some(
    (address) =>
      !reply.some((other) => sameAddress(other, address)) &&
      (!reply.length || !own.some((email) => sameAddress(address, { email }))),
  );
}
