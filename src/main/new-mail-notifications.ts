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
