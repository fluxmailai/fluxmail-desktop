import { parseMailtoUrl } from "../../shared/mailto";
import { composerBody } from "./composer-body";

/**
 * What the GPUI shell's reader and editor pages send for a clicked link. A mailto link opens the
 * shell's composer with its fields, as the Electron reading pane's `onMailto` does, with the body
 * as the editor HTML the Electron composer starts from. Any other link opens in the browser.
 */
export type LinkMessage =
  | { type: "open"; url: string }
  | { type: "mailto"; to: string; cc: string; bcc: string; subject: string; html: string };

export function linkMessage(href: string): LinkMessage {
  const mailto = parseMailtoUrl(href);
  if (!mailto) return { type: "open", url: href };
  const { body, ...fields } = mailto;
  return {
    type: "mailto",
    ...fields,
    html: body ? composerBody({ initialText: body }).html : "",
  };
}
