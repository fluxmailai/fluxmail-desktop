import { addressSchema, type Address, type MailMessage } from "./contracts";
import { replyTargets } from "./reply-recipients";

/**
 * Reads a recipient field as the composer's To, Cc and Bcc inputs hold it: addresses separated by
 * commas or semicolons, each a bare address or `Name <address>`, where a quoted name may itself
 * hold commas. `invalid` says whether any entry wasn't a valid address.
 */
export function parseAddressField(value: string): {
  addresses: Address[];
  invalid: boolean;
} {
  const entries = splitAddressEntries(value);
  const addresses = entries
    .map((entry) => entry.trim())
    .filter(Boolean)
    .flatMap((entry) => {
      const match = entry.match(/^(.*?)\s*<([^>]+)>$/);
      const email = (match?.[2] ?? entry).trim();
      const rawName = match?.[1]?.trim();
      const name =
        rawName?.startsWith('"') && rawName.endsWith('"')
          ? rawName.slice(1, -1).replaceAll('\\"', '"')
          : rawName;
      const address = { email, ...(name ? { name } : {}) };
      return addressSchema.safeParse(address).success ? [address] : [];
    });
  return {
    addresses,
    invalid: addresses.length !== entries.filter((entry) => entry.trim()).length,
  };
}

function splitAddressEntries(value: string): string[] {
  const entries: string[] = [];
  let current = "";
  let quoted = false;
  let angleDepth = 0;
  for (let index = 0; index < value.length; index += 1) {
    const character = value[index]!;
    if (character === '"' && value[index - 1] !== "\\") quoted = !quoted;
    if (!quoted && character === "<") angleDepth += 1;
    if (!quoted && character === ">") angleDepth = Math.max(0, angleDepth - 1);
    if (!quoted && angleDepth === 0 && (character === "," || character === ";")) {
      entries.push(current);
      current = "";
    } else {
      current += character;
    }
  }
  entries.push(current);
  return entries;
}

/** Who a reply goes to, written as the To field holds it. */
export function replyRecipient(accountEmail: string, message: MailMessage): string {
  const ownAddress = accountEmail.toLowerCase();
  const externalReplyTargets = replyTargets(message).filter(
    (address) => address.email.toLowerCase() !== ownAddress,
  );
  if (externalReplyTargets.length) return externalReplyTargets.map(formatAddress).join(", ");
  const recipient = message.to.find((address) => address.email.toLowerCase() !== ownAddress);
  return formatAddress(recipient);
}

function formatAddress(address?: { name?: string; email: string }): string {
  if (!address) return "";
  if (!address.name) return address.email;
  const name = /[,;"]/.test(address.name)
    ? `"${address.name.replaceAll('"', '\\"')}"`
    : address.name;
  return `${name} <${address.email}>`;
}

export function formatAddresses(addresses?: Array<{ name?: string; email: string }>): string {
  return (addresses ?? []).map(formatAddress).join(", ");
}
