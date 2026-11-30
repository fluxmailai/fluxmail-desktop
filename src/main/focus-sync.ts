/**
 * Returning to the window syncs mail sent or changed elsewhere while it was in the background,
 * but switching back and forth quickly doesn't start a sync each time.
 */
export const FOCUS_SYNC_MIN_INTERVAL_MS = 15_000;

/**
 * Whether focusing the window should sync now, given when the last sync started. Both times come
 * from a monotonic clock such as `performance.now()`, so a system clock change can't stall it.
 */
export function shouldSyncOnFocus(lastSyncStartedAt: number | undefined, now: number): boolean {
  return lastSyncStartedAt === undefined || now - lastSyncStartedAt >= FOCUS_SYNC_MIN_INTERVAL_MS;
}
