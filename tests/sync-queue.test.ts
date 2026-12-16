import { describe, expect, it, vi } from "vitest";
import { createSyncQueue, type SyncTrigger } from "../src/main/sync-queue";

function deferredRuns() {
  const runs: Array<{ trigger: SyncTrigger; view?: string; finish(): void }> = [];
  const run = vi.fn(
    (trigger: SyncTrigger, input?: { view: string }) =>
      new Promise<void>((resolve) => {
        runs.push({ trigger, view: input?.view, finish: resolve });
      }),
  );
  return { run, runs };
}

describe("createSyncQueue", () => {
  it("lets a poll join the sync that is already running", async () => {
    const { run, runs } = deferredRuns();
    const refresh = createSyncQueue(run).request;

    const first = refresh("poll");
    const second = refresh("poll");
    runs[0]?.finish();
    await Promise.all([first, second]);

    expect(run).toHaveBeenCalledOnce();
  });

  it("runs a connect refresh after a running poll instead of dropping it", async () => {
    const { run, runs } = deferredRuns();
    const refresh = createSyncQueue(run).request;

    void refresh("poll");
    let connected = false;
    const connect = refresh("mutation").then(() => {
      connected = true;
    });
    runs[0]?.finish();
    await vi.waitFor(() => expect(runs).toHaveLength(2));
    expect(connected).toBe(false);
    runs[1]?.finish();
    await connect;

    expect(run.mock.calls.map((call) => call[0])).toEqual(["poll", "mutation"]);
  });

  it("merges requests that wait behind the same sync into the strongest one", async () => {
    const { run, runs } = deferredRuns();
    const refresh = createSyncQueue(run).request;

    void refresh("poll");
    const connect = refresh("mutation");
    const manual = refresh("manual", { view: "sent" });
    const poll = refresh("poll");
    runs[0]?.finish();
    await vi.waitFor(() => expect(runs).toHaveLength(2));
    runs[1]?.finish();
    await Promise.all([connect, manual, poll]);

    expect(runs.map((entry) => [entry.trigger, entry.view])).toEqual([
      ["poll", undefined],
      // A queued sync reads the open mailbox when it starts, so it gets no input.
      ["manual", undefined],
    ]);
  });

  it("runs the queued sync even when the running one fails", async () => {
    const run = vi
      .fn<(trigger: SyncTrigger) => Promise<void>>()
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValue(undefined);
    const refresh = createSyncQueue(run).request;

    const failed = refresh("poll").catch(() => undefined);
    await refresh("manual");
    await failed;

    expect(run.mock.calls.map((call) => call[0])).toEqual(["poll", "manual"]);
  });

  it("keeps a waiting manual refresh when a connect refresh joins it", async () => {
    const { run, runs } = deferredRuns();
    const queue = createSyncQueue(run);

    void queue.request("poll");
    expect(queue.isBusy()).toBe(true);
    const manual = queue.request("manual", { view: "sent" });
    const connect = queue.request("mutation");
    runs[0]?.finish();
    await vi.waitFor(() => expect(runs).toHaveLength(2));
    runs[1]?.finish();
    await Promise.all([manual, connect]);

    expect(runs[1]).toMatchObject({ trigger: "manual" });
    expect(queue.isBusy()).toBe(false);
  });

  it("does not start a second sync while a waiting one is about to start", async () => {
    const { run, runs } = deferredRuns();
    const queue = createSyncQueue(run);

    void queue.request("poll");
    void queue.request("manual");
    runs[0]?.finish();
    // Requests on every microtask between the poll ending and the queued sync starting. How many
    // there are depends on the JavaScript engine, so this stops when the queued sync starts.
    let requests = 0;
    while (runs.length < 2) {
      expect(requests).toBeLessThan(100);
      void queue.request("mutation");
      expect(queue.isBusy()).toBe(true);
      requests += 1;
      await Promise.resolve();
    }
    expect(requests).toBeGreaterThan(0);
    runs[1]?.finish();
    await vi.waitFor(() => expect(queue.isBusy()).toBe(false));

    expect(runs.map((entry) => entry.trigger)).toEqual(["poll", "manual"]);
  });
});
