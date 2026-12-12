import type { MailMessage } from "../shared/contracts";

/**
 * Which messages of an open conversation show expanded, and which fold behind a count row. The
 * Electron reading pane and the GPUI shell's reader share these rules.
 */

export const NO_MESSAGE_IDS: ReadonlySet<string> = new Set();

/** Adds the messages a fresh load reports as unread, which open expanded and stay that way. */
export function withUnreadMessageIds(
  current: ReadonlySet<string>,
  messages: readonly MailMessage[],
): ReadonlySet<string> {
  const added = messages.filter((message) => !message.flags.read && !current.has(message.id));
  return added.length ? new Set([...current, ...added.map((message) => message.id)]) : current;
}

/** The fewest collapsed messages worth replacing with a count row. */
export const MIN_FOLDED_MESSAGES = 2;

/**
 * The collapsed messages a long conversation folds behind a count row when it opens. The first
 * message and the two newest always keep their own cards, as do expanded messages.
 */
export function foldableMessageIds(
  messages: readonly MailMessage[],
  expanded: (message: MailMessage) => boolean,
): ReadonlySet<string> {
  const ids = new Set<string>();
  let run: string[] = [];
  const endRun = () => {
    if (run.length >= MIN_FOLDED_MESSAGES) for (const id of run) ids.add(id);
    run = [];
  };
  for (const message of messages.slice(1, -2)) {
    if (expanded(message)) endRun();
    else run.push(message.id);
  }
  endRun();
  return ids.size ? ids : NO_MESSAGE_IDS;
}
