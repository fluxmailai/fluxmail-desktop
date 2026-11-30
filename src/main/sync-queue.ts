import type { ThreadListInput } from "../shared/contracts";

export type SyncTrigger = "startup" | "poll" | "manual" | "resume" | "mutation";

type RunSync = (trigger: SyncTrigger, input?: ThreadListInput) => Promise<void>;
type QueuedSync = { trigger: SyncTrigger; done: Promise<void> };

/** A merged sync keeps the trigger that does the most, so a quick one can't downgrade it. */
const TRIGGER_PRIORITY: Record<SyncTrigger, number> = {
  poll: 0,
  mutation: 1,
  startup: 2,
  resume: 3,
  manual: 4,
};

export interface SyncQueue {
  request(trigger: SyncTrigger, input?: ThreadListInput): Promise<void>;
  /** Whether a sync is running, so a new request would wait for it first. */
  isBusy(): boolean;
}

/**
 * Runs one mail sync at a time. A poll that finds a sync running joins it, because it has nothing
 * to add. Any other trigger, such as connecting an account, runs once the current sync finishes,
 * because it may need mail the running sync started too early to see. Requests that arrive while
 * one is already waiting share that next sync, which uses the strongest trigger. A queued sync
 * passes no input, so it syncs whichever mailbox is open when it starts.
 */
export function createSyncQueue(run: RunSync): SyncQueue {
  let running: Promise<void> | undefined;
  let queued: QueuedSync | undefined;

  const start = (trigger: SyncTrigger, input?: ThreadListInput): Promise<void> => {
    const sync = run(trigger, input).finally(() => {
      if (running === sync) running = undefined;
    });
    running = sync;
    return sync;
  };

  const request = (trigger: SyncTrigger, input?: ThreadListInput): Promise<void> => {
    // A waiting sync is checked first: the running one clears itself a few microtasks before
    // the waiting one starts, and a request in between must not start a second sync.
    if (queued) {
      if (TRIGGER_PRIORITY[trigger] > TRIGGER_PRIORITY[queued.trigger]) queued.trigger = trigger;
      return queued.done;
    }
    if (!running) return start(trigger, input);
    if (trigger === "poll") return running;
    const next: QueuedSync = {
      trigger,
      done: running
        .catch(() => undefined)
        .then(() => {
          queued = undefined;
          return start(next.trigger);
        }),
    };
    queued = next;
    return next.done;
  };
  return { request, isBusy: () => running !== undefined || queued !== undefined };
}
