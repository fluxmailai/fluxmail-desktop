/** How long without input before a focused window no longer counts as one the user is reading. */
export const NEW_MAIL_IDLE_SECONDS = 60;

/** Electron's `powerMonitor.getSystemIdleState` result. */
export type SystemIdleState = "active" | "idle" | "locked" | "unknown";

/**
 * Whether new mail should show a system notification. The new mail is already on screen while
 * the user has the window in front, including after they click Refresh. A focused window on a
 * locked or idle computer still notifies, so mail found while the user is away reaches
 * Notification Center.
 */
export function shouldNotifyNewMail(windowFocused: boolean, idleState: SystemIdleState): boolean {
  return !windowFocused || idleState === "idle" || idleState === "locked";
}

export interface NewMailNotification {
  title: string;
  body: string;
}

/**
 * The notification for messages that just arrived in an account, newest first: the sender and
 * subject of one message, or a count for several.
 */
export function newMailNotification(
  messages: ReadonlyArray<{ from?: { name?: string; email: string }; subject: string }>,
  accountEmail: string,
): NewMailNotification {
  const count = messages.length;
  const latest = messages[0];
  if (count === 1 && latest)
    return {
      title: latest.from?.name || latest.from?.email || accountEmail,
      body: latest.subject || "(no subject)",
    };
  return { title: `${count} new messages`, body: `New mail in ${accountEmail}` };
}
