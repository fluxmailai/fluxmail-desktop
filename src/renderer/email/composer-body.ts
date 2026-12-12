import type { ComposeAttachment } from "../../shared/contracts";
import { replyWithoutQuotedText } from "../../shared/quoted-reply";
import { attachmentsWithoutQuotedInline, replyWithoutQuotedHtml } from "./quoted-reply";

/** What a saved draft seeds the composer with. */
export interface DraftSeed {
  initialHtml?: string;
  initialText?: string;
  replyToMessageId?: string;
  /** The message the saved draft already quotes, when it can be identified. */
  quotedMessageId?: string;
  initialAttachments?: ComposeAttachment[];
}

/**
 * Seeds the editor with the reply itself. A saved reply carries the quoted message, and the
 * editor cannot round-trip the original markup, so the quote is left out here and appended again
 * from the original message when the reply is sent. That only reproduces the draft when the quote
 * belongs to the message this reply answers, so any other quote stays in the body.
 */
export function composerBody(seed: DraftSeed): {
  html: string;
  text: string;
  attachments: ComposeAttachment[];
} {
  const attachments = seed.initialAttachments ?? [];
  const saved = {
    html: seed.initialHtml ?? htmlFromText(seed.initialText ?? ""),
    text: seed.initialText ?? textFromHtml(seed.initialHtml),
    attachments,
  };
  if (!seed.replyToMessageId) return saved;
  const replyHtml = seed.initialHtml ? replyWithoutQuotedHtml(seed.initialHtml) : undefined;
  const replyText =
    seed.initialText === undefined ? undefined : replyWithoutQuotedText(seed.initialText);
  const quoted = Boolean(replyHtml?.quoted || replyText?.quoted);
  if (quoted && seed.quotedMessageId !== seed.replyToMessageId) return saved;
  const text = replyText ? replyText.text : textFromHtml(replyHtml?.html);
  const html = replyHtml?.html ?? htmlFromText(text);
  return {
    html,
    text,
    attachments: quoted ? attachmentsWithoutQuotedInline(attachments, html) : attachments,
  };
}

function textFromHtml(value?: string): string {
  if (!value) return "";
  const document = new DOMParser().parseFromString(value, "text/html");
  return document.body.textContent?.trim() ?? "";
}

function htmlFromText(value: string): string {
  const escaped = value.replace(
    /[&<>]/g,
    (character) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[character]!,
  );
  return `<p>${escaped.replaceAll("\n", "<br>")}</p>`;
}
