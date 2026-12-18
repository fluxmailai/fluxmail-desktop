import { afterEach, describe, expect, it, vi } from "vitest";
import type { DesktopAnalytics } from "../src/main/analytics";
import {
  buildDemoMessages,
  DEMO_ACCOUNT_EMAIL,
  DEMO_ACCOUNT_ID,
  DEMO_THREAD_SPECS,
} from "../src/main/demo-fixtures";
import { FakeFluxmailRuntime } from "../src/main/fake-runtime";
import { replyRecipients } from "../src/shared/reply-recipients";

const anchor = new Date(2026, 6, 20, 12, 0, 0);

afterEach(() => {
  vi.unstubAllEnvs();
  vi.useRealTimers();
});

describe("desktop demo fixtures", () => {
  it("builds the complete realistic inbox with stable identifiers", () => {
    const messages = buildDemoMessages(anchor);
    const threadIds = new Set(messages.map((message) => message.threadId));
    const messageIds = new Set(messages.map((message) => message.id));

    expect(DEMO_THREAD_SPECS).toHaveLength(89);
    expect(threadIds.size).toBe(89);
    expect(messageIds.size).toBe(messages.length);
    expect(messages.length).toBeGreaterThan(89);
    expect(buildDemoMessages(anchor)).toEqual(messages);
  });

  it("uses reserved example domains for every address", () => {
    const messages = buildDemoMessages(anchor);
    const addresses = messages.flatMap((message) => [
      ...(message.from ? [message.from] : []),
      ...message.to,
      ...(message.cc ?? []),
      ...(message.bcc ?? []),
      ...(message.replyTo ?? []),
    ]);

    expect(DEMO_ACCOUNT_EMAIL).toMatch(/@(?:[a-z0-9-]+\.)*example\.com$/);
    expect(messages.every((message) => message.accountId === DEMO_ACCOUNT_ID)).toBe(true);
    expect(addresses.length).toBeGreaterThan(messages.length);
    expect(
      addresses.every((candidate) => /@(?:[a-z0-9-]+\.)*example\.com$/i.test(candidate.email)),
    ).toBe(true);
  });

  it("covers realistic mailbox states and message content", () => {
    const messages = buildDemoMessages(anchor);
    const threadIds = (prefix: string) =>
      new Set(
        messages
          .filter((message) => message.threadId.includes(prefix))
          .map((message) => message.threadId),
      ).size;

    expect(threadIds("sales")).toBe(15);
    expect(threadIds("hiring")).toBe(14);
    expect(threadIds("internal")).toBe(15);
    expect(threadIds("investor")).toBe(8);
    expect(threadIds("support")).toBe(10);
    expect(threadIds("news")).toBe(20);
    expect(threadIds("personal")).toBe(7);

    expect(messages.some((message) => !message.flags.read)).toBe(true);
    expect(messages.some((message) => message.flags.starred)).toBe(true);
    expect(messages.some((message) => message.folder?.role === "all")).toBe(true);
    expect(messages.some((message) => message.folder?.role === "sent")).toBe(true);
    expect(messages.some((message) => message.attachments?.length)).toBe(true);
    expect(messages.every((message) => message.body?.html && message.body.text)).toBe(true);
  });

  it("adds portable reply headers to multi-message conversations", () => {
    const messages = buildDemoMessages(anchor).filter(
      (message) => message.threadId === "demo-thread-sales-001",
    );

    expect(messages).toHaveLength(3);
    expect(messages[0]?.headers).toEqual({
      "Message-ID": "<demo-thread-sales-001-m1@acme.example.com>",
    });
    expect(messages[2]?.headers).toMatchObject({
      "In-Reply-To": "<demo-thread-sales-001-m2@acme.example.com>",
      References:
        "<demo-thread-sales-001-m1@acme.example.com> <demo-thread-sales-001-m2@acme.example.com>",
    });
  });

  it("shows one row per conversation in the fake runtime", async () => {
    const runtime = new FakeFluxmailRuntime({
      analytics: {} as DesktopAnalytics,
      onCacheChanged() {},
      onLicenseChanged() {},
    });

    const page = await runtime.listThreads({ view: "all" });
    const salesThread = page.items.find((thread) => thread.id === "demo-thread-sales-001");
    const hiring = await runtime.listThreads({ view: "label", label: "Hiring/Eng" });

    expect(page.totalCount).toBe(89);
    expect(salesThread).toMatchObject({
      subject: "ACME × Northwind: pricing for the 2026 rollout",
      messageCount: 3,
      unread: true,
      starred: true,
    });
    expect(hiring.totalCount).toBeGreaterThan(0);
    expect(hiring.items.every((thread) => thread.labels.includes("Hiring/Eng"))).toBe(true);
    expect(runtime.unreadCount()).toBeGreaterThan(1);
  });

  it("serves a real file for every PDF and image attachment in the demo inbox", async () => {
    const runtime = new FakeFluxmailRuntime({
      analytics: {} as DesktopAnalytics,
      onCacheChanged() {},
      onLicenseChanged() {},
    });
    const files = buildDemoMessages().flatMap((message) =>
      (message.attachments ?? [])
        .filter((attachment) => /^(application\/pdf|image\/)/.test(attachment.mimeType))
        .map((attachment) => ({ message, attachment })),
    );

    expect(files.filter(({ attachment }) => attachment.mimeType.startsWith("image/"))).toHaveLength(
      1,
    );
    expect(files.length).toBeGreaterThan(5);
    for (const { message, attachment } of files) {
      const { content } = await runtime.attachment(message.accountId, message.id, attachment.id);
      const text = content.toString("latin1");
      if (attachment.mimeType === "image/png") {
        expect(content.subarray(0, 8)).toEqual(
          Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
        );
        expect(content).toHaveLength(attachment.sizeBytes);
      } else {
        expect(text.startsWith("%PDF-")).toBe(true);
        expect(text).toContain(`(${attachment.filename})`);
        expect(text.trimEnd().endsWith("%%EOF")).toBe(true);
      }
    }
  });

  it("shows scheduled drafts until they are canceled", async () => {
    vi.useFakeTimers();
    vi.setSystemTime("2026-07-23T12:00:00.000Z");
    const runtime = new FakeFluxmailRuntime({
      analytics: {
        status: vi.fn(() => ({ enabled: false, lockedByEnvironment: false })),
      } as unknown as DesktopAnalytics,
      onCacheChanged() {},
      onLicenseChanged() {},
    });
    const delivery = await runtime.schedule({
      accountId: DEMO_ACCOUNT_ID,
      to: [{ name: "Jamie", email: "jamie@example.com" }],
      subject: "Tomorrow's update",
      text: "Scheduled body",
      sendAt: "2026-07-24T12:00:00.000Z",
    });

    await expect(runtime.listThreads({ view: "scheduled" })).resolves.toMatchObject({
      totalCount: 1,
      items: [
        {
          senderName: "Jamie",
          subject: "Tomorrow's update",
          date: "2026-07-24T12:00:00.000Z",
        },
      ],
    });
    await expect(runtime.bootstrap({ status: "idle" })).resolves.toMatchObject({
      scheduledCount: 1,
      countsByAccount: {
        [DEMO_ACCOUNT_ID]: { scheduledCount: 1 },
      },
    });

    await runtime.cancelScheduled(delivery.scheduleId);

    await expect(runtime.listThreads({ view: "scheduled" })).resolves.toMatchObject({
      totalCount: 0,
      items: [],
    });

    const deletedDelivery = await runtime.schedule({
      accountId: DEMO_ACCOUNT_ID,
      to: [{ email: "jamie@example.com" }],
      subject: "Delete scheduled draft",
      text: "Delete this before delivery",
      sendAt: "2026-07-25T12:00:00.000Z",
    });
    await runtime.deleteDraft(DEMO_ACCOUNT_ID, deletedDelivery.draftId);
    await expect(runtime.listThreads({ view: "scheduled" })).resolves.toMatchObject({
      totalCount: 0,
      items: [],
    });

    const undoDelivery = await runtime.schedule({
      accountId: DEMO_ACCOUNT_ID,
      to: [{ email: "jamie@example.com" }],
      subject: "Undo window",
      text: "Not an explicit schedule",
      delaySeconds: 10,
    });
    await expect(runtime.listThreads({ view: "scheduled" })).resolves.toMatchObject({
      totalCount: 0,
      items: [],
    });
    await expect(runtime.bootstrap({ status: "idle" })).resolves.toMatchObject({
      scheduledCount: 0,
    });
    await runtime.cancelScheduled(undoDelivery.scheduleId);
    await runtime.shutdown();
  });

  it("addresses a pending undo-send reply as the engine does", async () => {
    const runtime = new FakeFluxmailRuntime({
      analytics: {} as DesktopAnalytics,
      onCacheChanged() {},
      onLicenseChanged() {},
    });
    const thread = await runtime.getThread(DEMO_ACCOUNT_ID, "demo-thread-sales-001");
    const original = thread.messages.find((message) => !message.flags.draft)!;

    await runtime.schedule({
      accountId: DEMO_ACCOUNT_ID,
      to: [],
      subject: `Re: ${original.subject}`,
      text: "Sounds good, thanks!",
      replyToMessageId: original.id,
      delaySeconds: 5,
    });

    const pending = (await runtime.getThread(DEMO_ACCOUNT_ID, thread.id)).messages.find(
      (message) => message.flags.draft,
    );
    expect(pending?.to).toEqual(replyRecipients(DEMO_ACCOUNT_EMAIL, original, false).to);
    expect(pending?.to.length).toBeGreaterThan(0);
    await runtime.shutdown();
  });

  it("keeps sent messages in Sent when archiving a mixed conversation", async () => {
    const runtime = new FakeFluxmailRuntime({
      analytics: {} as DesktopAnalytics,
      onCacheChanged() {},
      onLicenseChanged() {},
    });
    const target = {
      accountId: DEMO_ACCOUNT_ID,
      threadId: "demo-thread-sales-001",
    };

    expect((await runtime.listThreads({ view: "inbox" })).items).toContainEqual(
      expect.objectContaining({ id: target.threadId }),
    );
    expect((await runtime.listThreads({ view: "sent" })).items).toContainEqual(
      expect.objectContaining({ id: target.threadId }),
    );

    await runtime.modify([target], { type: "archive" });

    expect((await runtime.listThreads({ view: "inbox" })).items).not.toContainEqual(
      expect.objectContaining({ id: target.threadId }),
    );
    expect((await runtime.listThreads({ view: "sent" })).items).toContainEqual(
      expect.objectContaining({ id: target.threadId }),
    );
  });

  it("keeps the latest requested undo when fake mutations finish out of order", async () => {
    vi.stubEnv("FLUXMAIL_DESKTOP_FAKE_ARCHIVE_DELAY_MS", "20");
    const runtime = new FakeFluxmailRuntime({
      analytics: {} as DesktopAnalytics,
      onCacheChanged() {},
      onLicenseChanged() {},
    });
    const inbox = (await runtime.listThreads({ view: "inbox" })).items;
    const archiveTarget = inbox[0]!;
    const starTarget = inbox.find((thread) => thread.id !== archiveTarget.id && !thread.starred)!;

    const delayedArchive = runtime.modify([{ threadId: archiveTarget.id }], { type: "archive" });
    const latest = await runtime.modify([{ threadId: starTarget.id }], {
      type: "star",
    });

    expect(latest.undoToken).toBeTruthy();
    await expect(delayedArchive).resolves.toEqual({});
    await expect(runtime.undo(latest.undoToken!)).resolves.toEqual({ undone: true });
    expect(
      (await runtime.listThreads({ view: "all" })).items.find(
        (thread) => thread.id === starTarget.id,
      )?.starred,
    ).toBe(false);
  });

  it("invalidates fake undo when a permanent action supersedes its target", async () => {
    const runtime = new FakeFluxmailRuntime({
      analytics: {} as DesktopAnalytics,
      onCacheChanged() {},
      onLicenseChanged() {},
    });
    const thread = (await runtime.listThreads({ view: "inbox" })).items[0]!;
    const target = [{ threadId: thread.id }];

    const starred = await runtime.modify(target, { type: "star" });
    await runtime.modify(target, { type: "delete" });

    await expect(runtime.undo(starred.undoToken!)).resolves.toEqual({ undone: false });
    expect((await runtime.listThreads({ view: "all" })).items).not.toContainEqual(
      expect.objectContaining({ id: thread.id }),
    );
  });

  it("adds a second account with its own mail, labels and counts when asked", async () => {
    vi.stubEnv("FLUXMAIL_DESKTOP_FAKE_SECOND_ACCOUNT", "1");
    vi.resetModules();
    const { FakeFluxmailRuntime: Runtime } = await import("../src/main/fake-runtime");
    const runtime = new Runtime({
      analytics: { status: () => ({ enabled: false, lockedByEnvironment: false }) } as never,
      onCacheChanged() {},
      onLicenseChanged() {},
    });
    const [first, second] = runtime.accounts();
    expect(first?.id).toBe(DEMO_ACCOUNT_ID);
    expect(second?.email).toBe("john.carter@northwind.example.com");

    const secondInbox = await runtime.listThreads({ view: "inbox", accountIds: [second!.id] });
    expect(secondInbox.items.map((thread) => thread.subject)).toEqual([
      "Offsite flights are booked",
      "Q1 planning review",
    ]);
    expect(secondInbox.items.every((thread) => thread.accountEmail === second!.email)).toBe(true);
    expect(runtime.unreadCount([second!.id])).toBe(1);
    expect(runtime.unreadCount()).toBe(runtime.unreadCount([first!.id]) + 1);

    const state = await runtime.bootstrap({ status: "idle" } as never);
    expect(state.countsByAccount[second!.id]).toEqual({
      unreadCount: 1,
      draftCount: 0,
      scheduledCount: 0,
    });
    expect(
      state.folders.filter((folder) => folder.accountId === second!.id && !folder.role),
    ).toEqual([{ accountId: second!.id, id: "Travel", name: "Travel" }]);

    const draft = await runtime.saveDraft({ accountId: second!.id, to: [], subject: "Hi" });
    expect((await runtime.getThread(second!.id, draft.messageId)).accountEmail).toBe(second!.email);

    const draftsBefore = state.draftCount;
    runtime.removeAccount(second!.id);
    expect(runtime.accounts()).toEqual([first]);
    // The second account's draft goes with it.
    expect((await runtime.bootstrap({ status: "idle" } as never)).draftCount).toBe(draftsBefore);
    expect(
      (await runtime.listThreads({ view: "all" })).items.some(
        (thread) => thread.accountId === second!.id,
      ),
    ).toBe(false);

    runtime.removeAccount(first!.id);
    expect((await runtime.listThreads({ view: "all" })).items).toEqual([]);
    expect(runtime.unreadCount()).toBe(0);
  });
});
