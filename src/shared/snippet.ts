import type { AccountInfo } from "./contracts";

const NAMED_ENTITIES = new Map([
  ["amp", "&"],
  ["lt", "<"],
  ["gt", ">"],
  ["quot", '"'],
  ["apos", "'"],
  ["nbsp", "\u00a0"],
]);

const ENTITY = /&(?:#(\d+)|#[xX]([0-9a-fA-F]+)|([a-zA-Z]+));/g;

/**
 * Returns a provider's snippet as display text. Gmail is the only provider that escapes snippets:
 * Outlook sends a plain-text preview and IMAP snippets are made from already decoded text, so
 * decoding theirs would turn a literal "&amp;" in a message into "&".
 */
export function readableSnippet(provider: AccountInfo["provider"], snippet: string): string {
  return provider === "gmail" ? decodeSnippet(snippet) : snippet;
}

/** Returns the message with its snippet as display text. */
export function withReadableSnippet<T extends { snippet?: string }>(
  provider: AccountInfo["provider"],
  message: T,
): T {
  if (message.snippet === undefined) return message;
  return { ...message, snippet: readableSnippet(provider, message.snippet) };
}

/**
 * Gmail returns message snippets HTML-escaped, so "don't" arrives as "don&#39;t". This turns
 * character references back into text in one pass, so "&amp;#39;" becomes "&#39;" and not "'".
 * Unknown or invalid references are left as they are.
 */
export function decodeSnippet(snippet: string): string {
  if (!snippet.includes("&")) return snippet;
  return snippet.replace(ENTITY, (match, decimal?: string, hex?: string, name?: string) => {
    if (name !== undefined) return NAMED_ENTITIES.get(name) ?? match;
    const codePoint = decimal !== undefined ? Number(decimal) : Number.parseInt(hex!, 16);
    if (!isValidCodePoint(codePoint)) return match;
    return String.fromCodePoint(codePoint);
  });
}

function isValidCodePoint(codePoint: number): boolean {
  if (!Number.isInteger(codePoint) || codePoint <= 0 || codePoint > 0x10ffff) return false;
  // Lone surrogates aren't characters.
  return codePoint < 0xd800 || codePoint > 0xdfff;
}
