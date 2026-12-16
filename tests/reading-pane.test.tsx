/** @vitest-environment jsdom */
import { createRef, StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  keepDeliveredReplyCard,
  ReadingPane,
  type ReadingPaneHandle,
} from "../src/renderer/components/ReadingPane";
import { quotedReplyCitation } from "../src/shared/quoted-reply";
import type {
  FluxmailDesktopApi,
  MailMessage,
  MailThread,
  ModifyActionInput,
  ThreadSummary,
} from "../src/shared/contracts";

vi.mock("../src/renderer/components/EmailHtml", () => ({
  // Tests finish rendering a body by calling `finishRendering` on its element.
  EmailHtml: ({ onReady }: { onReady?(): void }) => (
    <div
      data-email-body
      ref={(element) => {
        if (element) Object.assign(element, { finishRendering: () => onReady?.() });
      }}
    >
      Email body
    </div>
  ),
}));

globalThis.ResizeObserver = class ResizeObserver {
  observe(): void {}
  unobserve(): void {}
  disconnect(): void {}
} as unknown as typeof ResizeObserver;

// The editor measures its selection when its content changes, which jsdom cannot do.
Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect ??= () => new DOMRect();

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("ReadingPane", () => {
  it("announces when a conversation is opening", () => {
    const getThread = vi.fn(() => new Promise<MailThread>(() => undefined));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });

    renderPane(summary());

    expect(screen.getByRole("status").textContent).toBe("Opening conversation...");
  });

  it("reopens a recently viewed conversation without a loading state", async () => {
    let pending = false;
    const getThread = vi.fn(({ threadId }: { threadId: string }) =>
      pending
        ? new Promise<MailThread>(() => undefined)
        : Promise.resolve({
            ...detail(`Subject ${threadId}`, `${threadId}-message`),
            id: threadId,
          }),
    );
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const { rerender } = renderPane(summary());
    await screen.findByRole("heading", { name: "Subject thread-1" });
    rerender(paneElement(summary({ id: "thread-2" })));
    await screen.findByRole("heading", { name: "Subject thread-2" });

    pending = true;
    rerender(paneElement(summary()));

    expect(screen.getByRole("heading", { name: "Subject thread-1" })).toBeTruthy();
    expect(screen.queryByText("Opening conversation...")).toBeNull();
    expect(getThread).toHaveBeenCalledTimes(3);

    // A change to the open conversation, such as a sent reply, keeps it on screen while it loads.
    rerender(paneElement(summary({ messageCount: 2 })));
    expect(screen.getByRole("heading", { name: "Subject thread-1" })).toBeTruthy();
    expect(screen.queryByText("Opening conversation...")).toBeNull();
    expect(getThread).toHaveBeenCalledTimes(4);

    rerender(paneElement(summary({ id: "thread-3" })));
    expect(screen.getByRole("status").textContent).toBe("Opening conversation...");
  });

  it("keeps a sent reply on screen until the conversation's refresh arrives", async () => {
    const pendingThread = detail("Reply thread", "original-message");
    pendingThread.messages.push({
      ...pendingThread.messages[0]!,
      id: "pending-message",
      draftId: "pending-draft",
      from: { email: "me@example.com" },
      to: [{ email: "sender@example.com" }],
      date: "2026-07-21T12:00:00Z",
      flags: { read: true, starred: false, draft: true },
    });
    const sentThread = structuredClone(pendingThread);
    sentThread.messages[1] = {
      ...sentThread.messages[1]!,
      id: "sent-message",
      draftId: undefined,
      flags: { read: true, starred: false, draft: false },
    };
    let deliver!: (thread: MailThread) => void;
    const getThread = vi
      .fn()
      .mockResolvedValueOnce(pendingThread)
      .mockImplementationOnce(
        () =>
          new Promise<MailThread>((resolve) => {
            deliver = resolve;
          }),
      );
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const pending = summary({
      draft: true,
      draftId: "pending-draft",
      scheduleId: "pending-schedule",
      pendingSend: true,
      messageCount: 2,
      date: "2026-07-21T12:00:00Z",
    });
    const { container, rerender } = renderPane(pending);
    await screen.findByRole("heading", { name: "Reply thread" });
    const messageIds = () =>
      [...container.querySelectorAll<HTMLElement>(".message-card")].map(
        (card) => card.dataset.messageId,
      );
    expect(messageIds()).toEqual(["original-message", "pending-message"]);

    // Delivery clears the pending state before the refreshed conversation arrives.
    rerender(
      paneElement(
        summary({ messageCount: 2, date: "2026-07-21T12:00:05Z", draft: false, folderRoles: [] }),
      ),
    );
    expect(screen.queryByText("Opening conversation...")).toBeNull();
    expect(messageIds()).toEqual(["original-message", "pending-message"]);

    await act(async () => deliver(sentThread));
    expect(messageIds()).toEqual(["original-message", "sent-message"]);
  });

  it("keeps a sent composer up until the sent message has rendered", async () => {
    const original = detail("Handoff subject", "original-message");
    const delivered = structuredClone(original);
    delivered.messages.push({
      ...original.messages[0]!,
      id: "reply-message",
      from: { email: "me@example.com" },
      to: [{ email: "sender@example.com" }],
      date: "2026-07-21T12:00:00Z",
      body: { text: "Thanks" },
    });
    let current = original;
    const send = vi.fn(async () => ({ id: "reply-message", threadId: "thread-1" }));
    const onQuickReplyDirtyChange = vi.fn();
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => current) },
        drafts: { send },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    const element = (thread: ThreadSummary) => (
      <ReadingPane
        view="inbox"
        thread={thread}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={vi.fn()}
        onQuickReplyDirtyChange={onQuickReplyDirtyChange}
        undoSendDelaySeconds={0}
      />
    );
    const { container, rerender } = render(element(summary()));
    await screen.findByRole("heading", { name: "Handoff subject" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    await writeReply("Thanks");
    await waitFor(() => expect(onQuickReplyDirtyChange).toHaveBeenLastCalledWith(true));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(send).toHaveBeenCalledOnce());

    // Until the sent message shows, the composer stays, though it can't be used again, and
    // there is nothing left to discard.
    const slot = () => container.querySelector(".quick-reply-slot");
    await waitFor(() => expect(slot()?.hasAttribute("inert")).toBe(true));
    expect(onQuickReplyDirtyChange).toHaveBeenLastCalledWith(false);

    current = delivered;
    rerender(element(summary({ messageCount: 2, date: "2026-07-21T12:00:00Z" })));
    const card = await waitFor(() => {
      const element = container.querySelector<HTMLElement>('[data-message-id="reply-message"]');
      expect(element).not.toBeNull();
      return element!;
    });
    expect(card.classList.contains("message-card-staged")).toBe(true);
    expect(slot()).not.toBeNull();
    expect(onQuickReplyDirtyChange).toHaveBeenLastCalledWith(false);

    act(() =>
      card
        .querySelector<HTMLElement & { finishRendering(): void }>("[data-email-body]")!
        .finishRendering(),
    );

    await waitFor(() => expect(slot()).toBeNull());
    expect(card.classList.contains("message-card-staged")).toBe(false);
  });

  it("doesn't hold a sent composer for a message from someone else", async () => {
    const original = detail("Crossing subject", "original-message");
    const delivered = structuredClone(original);
    delivered.messages.push({
      ...original.messages[0]!,
      id: "other-message",
      from: { email: "colleague@example.com" },
      date: "2026-07-21T12:00:00Z",
      body: { text: "Me too" },
    });
    let current = original;
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => current) },
        drafts: { send: vi.fn(async () => ({ id: "reply-message", threadId: "thread-1" })) },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    const { container, rerender } = renderPane(summary());
    await screen.findByRole("heading", { name: "Crossing subject" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    await writeReply("Thanks");
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(container.querySelector(".quick-reply-slot[inert]")).not.toBeNull());

    current = delivered;
    rerender(paneElement(summary({ messageCount: 2, date: "2026-07-21T12:00:00Z" })));
    const card = await waitFor(() => {
      const element = container.querySelector<HTMLElement>('[data-message-id="other-message"]');
      expect(element).not.toBeNull();
      return element!;
    });
    act(() =>
      card
        .querySelector<HTMLElement & { finishRendering(): void }>("[data-email-body]")!
        .finishRendering(),
    );

    expect(card.classList.contains("message-card-staged")).toBe(false);
    expect(container.querySelector(".quick-reply-slot[inert]")).not.toBeNull();
  });

  it("closes the composer right away after a forward", async () => {
    const forward = vi.fn(async () => undefined);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => detail("Forward subject", "message-1")), forward },
        attachments: {
          prepare: vi.fn(async () => []),
          pick: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
        },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    const { container } = renderPane(summary());
    await screen.findByRole("heading", { name: "Forward subject" });
    fireEvent.click(screen.getByRole("button", { name: "Forward" }));
    fireEvent.change(await screen.findByRole("textbox", { name: "To" }), {
      target: { value: "friend@example.com" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(forward).toHaveBeenCalledOnce());

    await waitFor(() => expect(container.querySelector(".quick-reply-slot")).toBeNull());
  });

  it("closes a sent composer if the sent message doesn't appear", async () => {
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => detail("Timeout subject", "original-message")) },
        drafts: { send: vi.fn(async () => ({ id: "reply-message", threadId: "thread-1" })) },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    const { container } = renderPane(summary());
    await screen.findByRole("heading", { name: "Timeout subject" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    await writeReply("Thanks");
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      await act(async () => vi.advanceTimersByTimeAsync(0));
      expect(container.querySelector(".quick-reply-slot[inert]")).not.toBeNull();

      await act(async () => vi.advanceTimersByTimeAsync(2_000));

      expect(container.querySelector(".quick-reply-slot")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("opens a reply asked for during a refresh once the refresh arrives", async () => {
    const original = detail("Refresh subject", "original-message");
    const updated = structuredClone(original);
    updated.messages.push({
      ...original.messages[0]!,
      id: "newer-message",
      from: { email: "colleague@example.com" },
      date: "2026-07-21T12:00:00Z",
      body: { text: "Newer" },
    });
    let deliver!: (thread: MailThread) => void;
    const getThread = vi
      .fn()
      .mockResolvedValueOnce(original)
      .mockImplementationOnce(
        () =>
          new Promise<MailThread>((resolve) => {
            deliver = resolve;
          }),
      );
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    const ref = createRef<ReadingPaneHandle>();
    const { container, rerender } = renderPane(summary(), { ref });
    await screen.findByRole("heading", { name: "Refresh subject" });

    rerender(paneElement(summary({ messageCount: 2, date: "2026-07-21T12:00:00Z" }), { ref }));
    act(() => ref.current!.openComposer("reply"));
    expect(container.querySelector(".quick-reply")).toBeNull();

    await act(async () => deliver(updated));

    expect(container.querySelector(".quick-reply")).not.toBeNull();
    expect(
      container.querySelector<HTMLElement>('[data-message-id="newer-message"]'),
    ).not.toBeNull();
  });

  it("opens and closes the conversation find bar through its imperative handle", async () => {
    const getThread = vi.fn(async () => detail("Searchable subject", "message-1"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const ref = createRef<ReadingPaneHandle>();
    render(
      <ReadingPane
        ref={ref}
        view="inbox"
        thread={summary()}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={vi.fn()}
        onQuickReplyDirtyChange={vi.fn()}
      />,
    );
    await screen.findByText("Searchable subject");

    act(() => ref.current?.openFind());

    const input = screen.getByRole("textbox", { name: "Find in conversation" });
    expect(input.getAttribute("aria-keyshortcuts")).toBe("Meta+F Control+F");
    fireEvent.change(input, { target: { value: "missing" } });
    expect(screen.getByRole("status").textContent).toBe("No matches");

    fireEvent.keyDown(input, { key: "Escape" });

    expect(screen.queryByRole("textbox", { name: "Find in conversation" })).toBeNull();
  });

  it("keeps collapsed messages searchable and restores their collapsed state", async () => {
    const getThread = vi.fn(async () => detail("Searchable subject", "message-1"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const ref = createRef<ReadingPaneHandle>();
    render(
      <ReadingPane
        ref={ref}
        view="inbox"
        thread={summary()}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={vi.fn()}
        onQuickReplyDirtyChange={vi.fn()}
      />,
    );
    await screen.findByText("Searchable subject");

    fireEvent.click(screen.getByRole("button", { name: "Collapse message" }));
    expect(screen.queryByText("Email body")).toBeNull();

    act(() => ref.current?.openFind());
    fireEvent.change(screen.getByRole("textbox", { name: "Find in conversation" }), {
      target: { value: "Email" },
    });

    expect(screen.getByText("Email body")).toBeTruthy();
    expect(
      (screen.getByRole("button", { name: "Collapse message" }) as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.keyDown(screen.getByRole("textbox", { name: "Find in conversation" }), {
      key: "Escape",
    });

    expect(screen.queryByText("Email body")).toBeNull();
    expect(screen.getByRole("button", { name: "Expand message" })).toBeTruthy();
  });

  it("collapses older read messages and expands unread ones and the newest", async () => {
    const thread = threadWithMessages("Long conversation", [true, false, true, true]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ messageCount: 4 }));

    await screen.findByText("Long conversation");

    expect(messageToggleLabels()).toEqual([
      "Expand message",
      "Collapse message",
      "Expand message",
      "Collapse message",
    ]);
    expect(screen.getAllByText("Email body")).toHaveLength(2);

    fireEvent.click(screen.getAllByRole("button", { name: "Expand message" })[0]!);

    expect(messageToggleLabels()[0]).toBe("Collapse message");
    expect(screen.getAllByText("Email body")).toHaveLength(3);
  });

  it("collapses messages read since a remembered conversation was first opened", async () => {
    let read = false;
    const getThread = vi.fn(async ({ threadId }: { threadId: string }) =>
      threadId === "thread-1"
        ? threadWithMessages("Remembered conversation", [read, read])
        : { ...detail("Other conversation", "other-message"), id: threadId },
    );
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const { rerender } = renderPane(summary({ messageCount: 2 }));
    await screen.findByText("Remembered conversation");
    expect(messageToggleLabels()).toEqual(["Collapse message", "Collapse message"]);

    rerender(paneElement(summary({ id: "thread-2" })));
    await screen.findByText("Other conversation");
    read = true;
    rerender(paneElement(summary({ messageCount: 2 })));

    expect(messageToggleLabels()).toEqual(["Expand message", "Collapse message"]);
    await waitFor(() => expect(getThread).toHaveBeenCalledTimes(3));
    expect(messageToggleLabels()).toEqual(["Expand message", "Collapse message"]);
  });

  it("keeps the reader's expanded messages when the open conversation reloads", async () => {
    let thread = threadWithMessages("Growing conversation", [true, true, false]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    const { rerender } = renderPane(summary({ messageCount: 3 }));
    await screen.findByText("Growing conversation");
    fireEvent.click(screen.getAllByRole("button", { name: "Expand message" })[0]!);
    expect(messageToggleLabels()).toEqual([
      "Collapse message",
      "Expand message",
      "Collapse message",
    ]);

    // A reply arrives after the conversation was marked read.
    thread = threadWithMessages("Growing conversation", [true, true, true, false]);
    rerender(paneElement(summary({ messageCount: 4 })));

    await waitFor(() => expect(messageToggleLabels()).toHaveLength(4));
    expect(messageToggleLabels()).toEqual([
      "Collapse message",
      "Expand message",
      "Collapse message",
      "Collapse message",
    ]);
  });

  it("folds the collapsed middle of a long conversation behind a count row", async () => {
    const thread = threadWithMessages("Long thread", [true, true, true, true, true, false]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ messageCount: 6 }));
    await screen.findByText("Long thread");

    expect(shownMessageIds()).toEqual(["message-1", "message-5", "message-6"]);
    const row = screen.getByRole("button", { name: "Show 3 collapsed messages" });

    fireEvent.click(row);

    expect(shownMessageIds()).toEqual([
      "message-1",
      "message-2",
      "message-3",
      "message-4",
      "message-5",
      "message-6",
    ]);
    expect(screen.queryByRole("button", { name: /collapsed messages/ })).toBeNull();
    expect(document.activeElement).toBe(messageToggle("message-2"));
  });

  it("keeps short runs and unread messages out of the count rows", async () => {
    const thread = threadWithMessages("Split thread", [
      true,
      true,
      true,
      false,
      true,
      true,
      true,
      true,
    ]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ messageCount: 8 }));
    await screen.findByText("Split thread");

    expect(shownMessageIds()).toEqual(["message-1", "message-4", "message-7", "message-8"]);
    expect(
      screen
        .getAllByRole("button", { name: /collapsed messages/ })
        .map((button) => button.getAttribute("aria-label")),
    ).toEqual(["Show 2 collapsed messages", "Show 2 collapsed messages"]);

    // Revealing one row leaves the other folded, and a revealed message keeps its card.
    fireEvent.click(screen.getAllByRole("button", { name: /collapsed messages/ })[1]!);
    fireEvent.click(messageToggle("message-5"));
    fireEvent.click(messageToggle("message-5"));
    expect(shownMessageIds()).toEqual([
      "message-1",
      "message-4",
      "message-5",
      "message-6",
      "message-7",
      "message-8",
    ]);

    // A message the reader opened and closed again stays on screen.
    fireEvent.click(screen.getByRole("button", { name: "Show 2 collapsed messages" }));
    fireEvent.click(messageToggle("message-4"));
    expect(shownMessageIds()).toHaveLength(8);
  });

  it("shows every message while finding in a long conversation", async () => {
    const thread = threadWithMessages("Searchable thread", [true, true, true, true, true]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    const ref = createRef<ReadingPaneHandle>();
    renderPane(summary({ messageCount: 5 }), { ref });
    await screen.findByText("Searchable thread");
    expect(shownMessageIds()).toEqual(["message-1", "message-4", "message-5"]);

    act(() => ref.current?.openFind());
    fireEvent.change(screen.getByRole("textbox", { name: "Find in conversation" }), {
      target: { value: "Email" },
    });

    expect(shownMessageIds()).toHaveLength(5);
    expect(screen.getAllByText("Email body")).toHaveLength(5);

    fireEvent.keyDown(screen.getByRole("textbox", { name: "Find in conversation" }), {
      key: "Escape",
    });
    expect(shownMessageIds()).toEqual(["message-1", "message-4", "message-5"]);
  });

  it("keeps shown messages on screen when a long conversation reloads", async () => {
    let thread = threadWithMessages("Busy thread", [true, true, true, true, true]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    const { rerender } = renderPane(summary({ messageCount: 5 }));
    await screen.findByText("Busy thread");
    expect(shownMessageIds()).toEqual(["message-1", "message-4", "message-5"]);

    // Two replies arrive; the messages already shown keep their cards.
    thread = threadWithMessages("Busy thread", [true, true, true, true, true, true, false]);
    rerender(paneElement(summary({ messageCount: 7 })));

    await waitFor(() => expect(shownMessageIds()).toHaveLength(5));
    expect(shownMessageIds()).toEqual([
      "message-1",
      "message-4",
      "message-5",
      "message-6",
      "message-7",
    ]);
    expect(screen.getByRole("button", { name: "Show 2 collapsed messages" })).toBeTruthy();
  });

  it("unfolds a message that becomes one of the two newest", async () => {
    let thread = threadWithMessages("Shrinking thread", [true, true, true, true, true, true]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    const { rerender } = renderPane(summary({ messageCount: 6 }));
    await screen.findByText("Shrinking thread");
    expect(shownMessageIds()).toEqual(["message-1", "message-5", "message-6"]);

    // The newest message goes away, as an undone send's draft does.
    thread = threadWithMessages("Shrinking thread", [true, true, true, true, true]);
    rerender(paneElement(summary({ messageCount: 5 })));

    await waitFor(() => expect(shownMessageIds()).toEqual(["message-1", "message-4", "message-5"]));
    expect(screen.getByRole("button", { name: "Show 2 collapsed messages" })).toBeTruthy();

    // A reply arrives; the message revealed above keeps its card.
    thread = threadWithMessages("Shrinking thread", [true, true, true, true, true, false]);
    rerender(paneElement(summary({ messageCount: 6 })));

    await waitFor(() => expect(shownMessageIds()).toHaveLength(4));
    expect(shownMessageIds()).toEqual(["message-1", "message-4", "message-5", "message-6"]);
  });

  it("folds a long conversation again when it is reopened", async () => {
    const thread = threadWithMessages("Reopened thread", [true, true, true, true, true]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    const { rerender } = renderPane(summary({ messageCount: 5 }));
    await screen.findByText("Reopened thread");
    fireEvent.click(screen.getByRole("button", { name: "Show 2 collapsed messages" }));
    expect(shownMessageIds()).toHaveLength(5);

    rerender(
      <ReadingPane
        view="inbox"
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={vi.fn()}
        onQuickReplyDirtyChange={vi.fn()}
      />,
    );
    await screen.findByText("Select a conversation");
    rerender(paneElement(summary({ messageCount: 5 })));

    await screen.findByRole("button", { name: "Show 2 collapsed messages" });
    expect(shownMessageIds()).toEqual(["message-1", "message-4", "message-5"]);
  });

  it("reports when a conversation finishes loading, even when it fails", async () => {
    const onThreadLoaded = vi.fn();
    const getThread = vi
      .fn<() => Promise<MailThread>>()
      .mockResolvedValueOnce(detail("Loaded conversation", "message-1"))
      .mockRejectedValueOnce(new Error("Offline"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const first = summary();
    const { rerender } = renderPane(first, { onThreadLoaded });
    await screen.findByText("Loaded conversation");
    expect(onThreadLoaded).toHaveBeenCalledWith(first);

    const second = summary({ id: "thread-2" });
    rerender(paneElement(second, { onThreadLoaded }));

    await waitFor(() => expect(onThreadLoaded).toHaveBeenCalledWith(second));
  });

  it("shows full To, CC, and BCC recipient addresses", async () => {
    const thread = detail("Recipient details", "message-1");
    thread.messages[0]!.to = [
      { name: "Richard Chu", email: "richard@example.com" },
      { email: "second@example.com" },
    ];
    thread.messages[0]!.cc = [{ name: "Jamie Park", email: "jamie@example.com" }];
    thread.messages[0]!.bcc = [{ name: "Hidden Person", email: "hidden@example.com" }];
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary());

    await screen.findByText("Recipient details");

    const toRecipients = screen.getByText(
      "to Richard Chu <richard@example.com>, second@example.com",
    );
    expect(toRecipients.getAttribute("title")).toBe(
      "to Richard Chu <richard@example.com>, second@example.com",
    );
    expect(screen.getByText("cc Jamie Park <jamie@example.com>")).toBeTruthy();
    expect(screen.getByText("bcc Hidden Person <hidden@example.com>")).toBeTruthy();

    fireEvent.click(toRecipients);

    expect(screen.queryByText("Email body")).toBeNull();
    expect(screen.getByRole("button", { name: "Expand message" })).toBeTruthy();
  });

  it("reloads an open conversation when its message count changes", async () => {
    const getThread = vi
      .fn<() => Promise<MailThread>>()
      .mockResolvedValueOnce(detail("First subject", "message-1"))
      .mockResolvedValueOnce(detail("Updated subject", "message-2"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const initial = summary({ messageCount: 1, date: "2026-07-16T12:00:00Z" });
    const { rerender } = renderPane(initial);
    await screen.findByText("First subject");

    rerender(
      <ReadingPane
        view="inbox"
        thread={summary({ messageCount: 2, date: "2026-07-16T13:00:00Z" })}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={vi.fn()}
        onQuickReplyDirtyChange={vi.fn()}
      />,
    );

    await screen.findByText("Updated subject");
    await waitFor(() => expect(getThread).toHaveBeenCalledTimes(2));
  });

  it("offers restore without permanent delete for Gmail Trash", async () => {
    const getThread = vi.fn(async () => detail("Deleted subject", "message-1"));
    const onModify = vi.fn<(action: ModifyActionInput) => Promise<void>>(async () => undefined);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ folderRoles: ["trash"] }), { view: "trash", onModify });
    await screen.findByText("Deleted subject");

    fireEvent.click(screen.getByRole("button", { name: "Restore" }));

    expect(onModify).toHaveBeenNthCalledWith(1, { type: "untrash" });
    expect(screen.queryByRole("button", { name: "Delete permanently" })).toBeNull();
  });

  it("offers permanent delete when the account grants full Gmail access", async () => {
    const getThread = vi.fn(async () => detail("Deleted subject", "message-1"));
    const onModify = vi.fn<(action: ModifyActionInput) => Promise<void>>(async () => undefined);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ folderRoles: ["trash"] }), {
      view: "trash",
      onModify,
      allowPermanentDelete: true,
    });
    await screen.findByText("Deleted subject");

    fireEvent.click(screen.getByRole("button", { name: "Delete permanently" }));

    expect(onModify).toHaveBeenCalledWith({ type: "delete" });
  });

  it("hides Reply all when it would have the same recipients as Reply", async () => {
    const getThread = vi.fn(async () => detail("Direct message", "message-1"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary());

    await screen.findByText("Direct message");

    expect(screen.queryByRole("button", { name: "Reply all" })).toBeNull();
  });

  it("offers Reply all when the message has another recipient", async () => {
    const thread = detail("Group message", "message-1");
    thread.messages[0]!.to.push({ email: "teammate@example.com" });
    const getThread = vi.fn(async () => thread);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary());

    await screen.findByText("Group message");
    fireEvent.click(screen.getByRole("button", { name: "Reply all" }));

    expect(screen.getByText("Reply to everyone")).toBeTruthy();
  });

  it("opens a composer asked for before the conversation loads", async () => {
    const thread = detail("Group message", "message-1");
    thread.messages[0]!.to.push({ email: "teammate@example.com" });
    let resolveThread!: (value: MailThread) => void;
    const getThread = vi.fn(() => new Promise<MailThread>((resolve) => (resolveThread = resolve)));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const ref = createRef<ReadingPaneHandle>();
    renderPane(summary(), { ref });

    act(() => ref.current!.openComposer("replyAll"));
    await act(async () => resolveThread(thread));

    expect(await screen.findByText("Reply to everyone")).toBeTruthy();
  });

  it("turns a Reply all for a named conversation into Reply when no one else is included", async () => {
    const getThread = vi.fn(async () => detail("Direct message", "message-1"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const ref = createRef<ReadingPaneHandle>();
    renderPane(summary(), { ref });
    await screen.findByText("Direct message");

    act(() => ref.current!.openComposer("replyAll"));
    expect(screen.queryByText("Write a reply")).toBeNull();

    act(() => ref.current!.openComposer("replyAll", { accountId: "account-1", id: "thread-1" }));
    expect(await screen.findByText("Write a reply")).toBeTruthy();
    expect(screen.queryByText("Reply to everyone")).toBeNull();
  });

  it("forgets a waiting composer when the conversation fails to load", async () => {
    const getThread = vi
      .fn<() => Promise<MailThread>>()
      .mockRejectedValueOnce(new Error("Offline"))
      .mockResolvedValue(detail("Direct message", "message-1"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const ref = createRef<ReadingPaneHandle>();
    const { rerender } = renderPane(summary(), { ref });
    act(() => ref.current!.openComposer("reply", { accountId: "account-1", id: "thread-1" }));
    await waitFor(() => expect(paneCallbacks.onError).toHaveBeenCalledWith("Offline"));

    rerender(paneElement(summary({ date: "2026-07-16T13:00:00Z" }), { ref }));

    await screen.findByText("Direct message");
    expect(screen.queryByText("Write a reply")).toBeNull();
  });

  it("scrolls to the inline composer and offers scheduled send", async () => {
    const thread = detail("Reply subject", "message-1");
    thread.messages[0]!.to.push({ email: "teammate@example.com" });
    const getThread = vi.fn(async () => thread);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
        attachments: {
          prepare: vi.fn(async () => []),
          pick: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
        },
      } as unknown as FluxmailDesktopApi,
    });
    const { container } = renderPane(summary());
    await screen.findByText("Reply subject");
    const scroller = container.querySelector<HTMLElement>(".conversation-scroll")!;
    let scrollTop = 0;
    Object.defineProperties(scroller, {
      scrollHeight: { configurable: true, value: 1_200 },
      scrollTop: {
        configurable: true,
        get: () => scrollTop,
        set: (value: number) => {
          scrollTop = value;
        },
      },
    });

    fireEvent.click(screen.getByRole("button", { name: "Reply" }));

    expect(scrollTop).toBe(1_200);
    expect(container.querySelector(".quick-reply .send-button .lucide-send")).not.toBeNull();
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(true);
    expect(
      (screen.getByRole("button", { name: "More send options" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    scrollTop = 0;
    fireEvent.click(screen.getByRole("button", { name: "Reply all" }));
    expect(scrollTop).toBe(1_200);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    scrollTop = 0;
    fireEvent.click(screen.getByRole("button", { name: "Forward" }));
    await screen.findByRole("textbox", { name: "To" });
    expect(scrollTop).toBe(1_200);
    fireEvent.change(screen.getByRole("textbox", { name: "To" }), {
      target: { value: "friend@example.com" },
    });
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(
      false,
    );
    expect(
      (screen.getByRole("button", { name: "More send options" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("restores a saved reply draft inline with its reply target", async () => {
    const thread = detail("Saved reply", "original-message");
    thread.messages.push({
      ...thread.messages[0]!,
      id: "draft-message",
      draftId: "draft-1",
      from: { email: "me@example.com" },
      to: [{ email: "sender@example.com" }],
      body: { html: "<p>Saved answer</p>", text: "Saved answer" },
      flags: { read: true, starred: false, draft: true },
    });
    const send = vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" }));
    const onDraftFinished = vi.fn();
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
        drafts: {
          recipientFields: vi.fn(async () => undefined),
          save: vi.fn(async () => ({ draftId: "draft-1", messageId: "draft-message" })),
          delete: vi.fn(async () => undefined),
          send,
        },
        attachments: {
          prepare: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
          pick: vi.fn(async () => []),
        },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ draft: true, messageCount: 2 }), { onDraftFinished });

    expect(await screen.findByRole("region", { name: "Draft" })).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "New message" })).toBeNull();
    expect((screen.getByLabelText("Subject") as HTMLInputElement).value).toBe("Saved reply");
    await waitFor(() =>
      expect(document.querySelector(".inline-draft-composer .tiptap")?.textContent).toBe(
        "Saved answer",
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() =>
      expect(send).toHaveBeenCalledWith(
        expect.objectContaining({
          draftId: "draft-1",
          replyToMessageId: "original-message",
        }),
      ),
    );
    expect(onDraftFinished).toHaveBeenCalledOnce();
  });

  it("leaves the quoted message out of a reply draft reopened after undo", async () => {
    const thread = detail("Saved reply", "original-message");
    thread.messages.push({
      ...thread.messages[0]!,
      id: "draft-message",
      draftId: "draft-1",
      from: { email: "me@example.com" },
      to: [{ email: "sender@example.com" }],
      body: quotedDraftBody("Saved answer", thread.messages[0]!),
      attachments: [
        {
          id: "logo",
          filename: "logo.png",
          mimeType: "image/png",
          sizeBytes: 10,
          contentId: "<logo@example.com>",
          disposition: "inline",
        },
      ],
      flags: { read: true, starred: false, draft: true },
    });
    const send = vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" }));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
        drafts: {
          recipientFields: vi.fn(async () => undefined),
          save: vi.fn(async () => ({ draftId: "draft-1", messageId: "draft-message" })),
          delete: vi.fn(async () => undefined),
          send,
        },
        attachments: {
          prepare: vi.fn(async () => [
            {
              token: "logo-token",
              filename: "logo.png",
              mimeType: "image/png",
              sizeBytes: 10,
              contentId: "<logo@example.com>",
              disposition: "inline",
            },
          ]),
          release: vi.fn(async () => undefined),
          pick: vi.fn(async () => []),
        },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ draft: true, messageCount: 2 }));

    expect(await screen.findByRole("region", { name: "Draft" })).toBeTruthy();
    await waitFor(() =>
      expect(document.querySelector(".inline-draft-composer .tiptap")?.textContent).toBe(
        "Saved answer",
      ),
    );
    expect(screen.queryByText("logo.png")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => expect(send).toHaveBeenCalled());
    expect(send).toHaveBeenCalledWith(
      expect.objectContaining({
        draftId: "draft-1",
        replyToMessageId: "original-message",
        html: '<p style="margin: 0px;">Saved answer</p>',
        text: "Saved answer",
        attachments: [],
      }),
    );
  });

  it("answers the message a reply draft quotes instead of the newest one", async () => {
    const thread = detail("Saved reply", "original-message");
    const quotedBody = quotedDraftBody("Saved answer", thread.messages[0]!);
    thread.messages.push(
      {
        ...thread.messages[0]!,
        id: "later-message",
        from: { email: "someone@example.com" },
        date: "2026-07-18T12:00:00Z",
      },
      {
        ...thread.messages[0]!,
        id: "draft-message",
        draftId: "draft-1",
        from: { email: "me@example.com" },
        to: [{ email: "sender@example.com" }],
        body: quotedBody,
        flags: { read: true, starred: false, draft: true },
      },
    );
    const send = vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" }));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
        drafts: {
          recipientFields: vi.fn(async () => undefined),
          save: vi.fn(async () => ({ draftId: "draft-1", messageId: "draft-message" })),
          delete: vi.fn(async () => undefined),
          send,
        },
        attachments: {
          prepare: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
          pick: vi.fn(async () => []),
        },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ draft: true, messageCount: 3 }));

    expect(await screen.findByRole("region", { name: "Draft" })).toBeTruthy();
    await waitFor(() =>
      expect(document.querySelector(".inline-draft-composer .tiptap")?.textContent).toBe(
        "Saved answer",
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => expect(send).toHaveBeenCalled());
    expect(send).toHaveBeenCalledWith(
      expect.objectContaining({
        draftId: "draft-1",
        replyToMessageId: "original-message",
        html: '<p style="margin: 0px;">Saved answer</p>',
      }),
    );
  });

  it("keeps a quote it cannot attribute to a message in the conversation", async () => {
    const thread = detail("Saved reply", "original-message");
    const foreignQuote =
      "<p>Saved answer</p><p>Le 16 juillet 2026, sender@example.com a ecrit:</p>" +
      "<blockquote><p>Receipt</p></blockquote>";
    thread.messages.push(
      {
        ...thread.messages[0]!,
        id: "later-message",
        from: { email: "someone@example.com" },
        date: "2026-07-18T12:00:00Z",
      },
      {
        ...thread.messages[0]!,
        id: "draft-message",
        draftId: "draft-1",
        from: { email: "me@example.com" },
        to: [{ email: "sender@example.com" }],
        body: { html: foreignQuote, text: "Saved answer" },
        flags: { read: true, starred: false, draft: true },
      },
    );
    const send = vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" }));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
        drafts: {
          recipientFields: vi.fn(async () => undefined),
          save: vi.fn(async () => ({ draftId: "draft-1", messageId: "draft-message" })),
          delete: vi.fn(async () => undefined),
          send,
        },
        attachments: {
          prepare: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
          pick: vi.fn(async () => []),
        },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary({ draft: true, messageCount: 3 }));

    expect(await screen.findByRole("region", { name: "Draft" })).toBeTruthy();
    await waitFor(() =>
      expect(document.querySelector(".inline-draft-composer .tiptap")?.textContent).toContain(
        "Receipt",
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => expect(send).toHaveBeenCalled());
    expect(send).toHaveBeenCalledWith(
      expect.objectContaining({
        draftId: "draft-1",
        replyToMessageId: "later-message",
        html: foreignQuote.replaceAll("<p>", '<p style="margin: 0px;">'),
      }),
    );
  });

  it("opens the scheduled draft selected within a shared conversation", async () => {
    const thread = detail("Original subject", "original-message");
    thread.messages.push(
      {
        ...thread.messages[0]!,
        id: "first-draft-message",
        draftId: "first-draft",
        subject: "First scheduled reply",
        body: { text: "First body" },
        flags: { read: true, starred: false, draft: true },
      },
      {
        ...thread.messages[0]!,
        id: "second-draft-message",
        draftId: "second-draft",
        subject: "Second scheduled reply",
        body: { text: "Second body" },
        flags: { read: true, starred: false, draft: true },
      },
    );
    const getThread = vi.fn(async () => thread);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
        drafts: {
          recipientFields: vi.fn(async () => undefined),
        },
        attachments: {
          prepare: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
        },
      } as unknown as FluxmailDesktopApi,
    });
    const onError = vi.fn();
    const onQuickReplyDirtyChange = vi.fn();
    const scheduledPane = (selected: ThreadSummary) => (
      <ReadingPane
        view="scheduled"
        thread={selected}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={onError}
        onQuickReplyDirtyChange={onQuickReplyDirtyChange}
        undoSendDelaySeconds={0}
      />
    );
    const { rerender } = render(
      scheduledPane(
        summary({
          draft: true,
          draftId: "first-draft",
          scheduleId: "first-schedule",
          messageCount: 3,
        }),
      ),
    );

    expect(((await screen.findByLabelText("Subject")) as HTMLInputElement).value).toBe(
      "First scheduled reply",
    );
    // The editor mounts a render after the subject field, so wait for its text too.
    await waitFor(() =>
      expect(document.querySelector(".inline-draft-composer .tiptap")?.textContent).toBe(
        "First body",
      ),
    );

    rerender(
      scheduledPane(
        summary({
          draft: true,
          draftId: "second-draft",
          scheduleId: "second-schedule",
          messageCount: 3,
        }),
      ),
    );

    await waitFor(() =>
      expect((screen.getByLabelText("Subject") as HTMLInputElement).value).toBe(
        "Second scheduled reply",
      ),
    );
    await waitFor(() =>
      expect(document.querySelector(".inline-draft-composer .tiptap")?.textContent).toBe(
        "Second body",
      ),
    );
    await act(async () => {
      cleanup();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  });

  it("shows an undo-pending draft as a message preview", async () => {
    const thread = detail("Pending reply", "original-message");
    thread.messages.push({
      ...thread.messages[0]!,
      id: "pending-message",
      draftId: "pending-draft",
      from: { email: "me@example.com" },
      to: [{ email: "sender@example.com" }],
      body: { text: "Pending answer" },
      flags: { read: true, starred: false, draft: true },
    });
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });

    renderPane(
      summary({
        draft: true,
        draftId: "pending-draft",
        scheduleId: "pending-schedule",
        pendingSend: true,
        messageCount: 2,
      }),
    );

    await screen.findByText("Pending reply");
    expect(messageToggleLabels()).toEqual(["Expand message", "Collapse message"]);
    expect(screen.queryByRole("region", { name: "Draft" })).toBeNull();
    expect(screen.queryByLabelText("Subject")).toBeNull();
  });

  it("hides reply actions when an undo-pending draft is the only message", async () => {
    const thread = detail("Pending message", "pending-message");
    thread.messages[0] = {
      ...thread.messages[0]!,
      draftId: "pending-draft",
      from: { email: "me@example.com" },
      to: [{ email: "friend@example.com" }],
      body: { text: "Pending body" },
      flags: { read: true, starred: false, draft: true },
    };
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
      } as unknown as FluxmailDesktopApi,
    });

    renderPane(
      summary({
        draft: true,
        draftId: "pending-draft",
        scheduleId: "pending-schedule",
        pendingSend: true,
      }),
    );

    await screen.findByText("Pending message");
    expect(screen.queryByRole("button", { name: "Reply" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Forward" })).toBeNull();
  });

  it("keeps an edited draft mounted when its refreshed summary date changes", async () => {
    const thread = detail("Saved reply", "original-message");
    thread.messages.push({
      ...thread.messages[0]!,
      id: "draft-message",
      draftId: "draft-1",
      to: [{ email: "sender@example.com" }],
      body: { html: "<p>Saved answer</p>", text: "Saved answer" },
      flags: { read: true, starred: false, draft: true },
    });
    const getThread = vi.fn(async () => thread);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
        drafts: {
          recipientFields: vi.fn(async () => undefined),
          save: vi.fn(async () => ({ draftId: "draft-1", messageId: "draft-message" })),
          delete: vi.fn(async () => undefined),
          send: vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" })),
        },
        attachments: {
          prepare: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
          pick: vi.fn(async () => []),
        },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    const onModify = vi.fn(async () => undefined);
    const onError = vi.fn();
    const onQuickReplyDirtyChange = vi.fn();
    const rendered = render(
      <ReadingPane
        view="inbox"
        thread={summary({ draft: true, messageCount: 2 })}
        labels={[]}
        allowPermanentDelete={false}
        onModify={onModify}
        onError={onError}
        onQuickReplyDirtyChange={onQuickReplyDirtyChange}
      />,
    );
    const subject = (await screen.findByLabelText("Subject")) as HTMLInputElement;
    fireEvent.change(subject, { target: { value: "Edited subject" } });

    rendered.rerender(
      <ReadingPane
        view="inbox"
        thread={summary({
          draft: true,
          messageCount: 2,
          date: "2026-07-16T13:00:00Z",
        })}
        labels={[]}
        allowPermanentDelete={false}
        onModify={onModify}
        onError={onError}
        onQuickReplyDirtyChange={onQuickReplyDirtyChange}
      />,
    );

    expect(screen.getByLabelText("Subject")).toBe(subject);
    expect(subject.value).toBe("Edited subject");
    expect(getThread).toHaveBeenCalledTimes(2);
  });

  it("keeps the inline draft open when coordinated navigation cannot save it", async () => {
    const thread = detail("Saved reply", "original-message");
    thread.messages.push({
      ...thread.messages[0]!,
      id: "draft-message",
      draftId: "draft-1",
      to: [{ email: "sender@example.com" }],
      body: { text: "Saved answer" },
      flags: { read: true, starred: false, draft: true },
    });
    const save = vi.fn(async () => {
      throw new Error("Save failed");
    });
    const onError = vi.fn();
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
        drafts: {
          recipientFields: vi.fn(async () => undefined),
          save,
          delete: vi.fn(async () => undefined),
          send: vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" })),
        },
        attachments: {
          prepare: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
          pick: vi.fn(async () => []),
        },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    const ref = createRef<ReadingPaneHandle>();
    render(
      <ReadingPane
        ref={ref}
        view="inbox"
        thread={summary({ draft: true, messageCount: 2 })}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={onError}
        onQuickReplyDirtyChange={vi.fn()}
      />,
    );
    fireEvent.change(await screen.findByLabelText("Subject"), {
      target: { value: "Unsaved edit" },
    });

    let closed = true;
    await act(async () => {
      closed = (await ref.current?.closeDraft()) ?? true;
    });

    expect(closed).toBe(false);
    expect(screen.getByRole("region", { name: "Draft" })).toBeTruthy();
    expect(onError).toHaveBeenCalledWith("Save failed");
  });

  it("shows the inline forward composer with the original attachments", async () => {
    const message = detail("Forward subject", "message-1").messages[0]!;
    message.attachments = [
      {
        id: "attachment-1",
        filename: "report.pdf",
        mimeType: "application/pdf",
        sizeBytes: 128,
      },
    ];
    const getThread = vi.fn(async () => ({
      ...detail("Forward subject", "message-1"),
      messages: [message],
    }));
    const prepared = {
      token: "prepared-attachment",
      filename: "report.pdf",
      mimeType: "application/pdf",
      sizeBytes: 128,
    };
    const prepare = vi.fn(async () => [prepared]);
    const release = vi.fn(async () => undefined);
    const forward = vi.fn(async () => undefined);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread, forward },
        attachments: {
          prepare,
          release,
          pick: vi.fn(async () => []),
        },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary(), { strict: true });
    await screen.findByText("Forward subject");

    fireEvent.click(screen.getByRole("button", { name: "Forward" }));

    expect(await screen.findByRole("textbox", { name: "To" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Remove report.pdf" })).toBeTruthy();
    expect(prepare).toHaveBeenCalledWith({
      accountId: "account-1",
      messageId: "message-1",
      attachments: message.attachments,
    });
    expect(release).not.toHaveBeenCalled();

    fireEvent.change(screen.getByRole("textbox", { name: "To" }), {
      target: { value: "friend@example.com" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() =>
      expect(forward).toHaveBeenCalledWith(
        expect.objectContaining({
          target: { accountId: "account-1", threadId: "thread-1" },
          messageId: "message-1",
          to: [{ email: "friend@example.com" }],
          attachments: [prepared],
          includeAttachments: false,
        }),
      ),
    );
    expect(release).toHaveBeenCalledWith([prepared.token]);
  });

  it("confirms before replacing a dirty inline composer", async () => {
    const getThread = vi.fn(async () => detail("Reply subject", "message-1"));
    const attachment = {
      token: "reply-attachment",
      filename: "draft.txt",
      mimeType: "text/plain",
      sizeBytes: 32,
    };
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
        attachments: {
          pick: vi.fn(async () => [attachment]),
          release: vi.fn(async () => undefined),
        },
      } as unknown as FluxmailDesktopApi,
    });
    const confirmDiscard = vi.spyOn(window, "confirm").mockReturnValue(false);
    renderPane(summary());
    await screen.findByText("Reply subject");

    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    fireEvent.click(screen.getByRole("button", { name: "Attach files" }));
    await screen.findByRole("button", { name: "Remove draft.txt" });
    await waitFor(() =>
      expect(paneCallbacks.onQuickReplyDirtyChange).toHaveBeenLastCalledWith(true),
    );
    fireEvent.click(screen.getByRole("button", { name: "Forward" }));

    expect(confirmDiscard).toHaveBeenCalledWith("Discard this unsent message?");
    expect(screen.getByRole("button", { name: "Remove draft.txt" })).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "To" })).toBeNull();

    confirmDiscard.mockReturnValue(true);
    fireEvent.click(screen.getByRole("button", { name: "Forward" }));
    const to = await screen.findByRole("textbox", { name: "To" });
    fireEvent.change(to, { target: { value: "friend@example.com" } });
    confirmDiscard.mockReturnValue(false);
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));

    expect((screen.getByRole("textbox", { name: "To" }) as HTMLInputElement).value).toBe(
      "friend@example.com",
    );

    confirmDiscard.mockReturnValue(true);
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    expect(screen.getByText("Write a reply")).toBeTruthy();
  });

  it("closes the quick-reply editor after its contents are discarded", async () => {
    const getThread = vi.fn(async () => detail("Reply subject", "message-1"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const rendered = renderPane(summary(), { quickReplyDiscardVersion: 0 });
    await screen.findByText("Reply subject");
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    expect(screen.getByText("Write a reply")).toBeTruthy();

    rendered.rerender(
      <ReadingPane
        view="inbox"
        thread={summary()}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={vi.fn()}
        onQuickReplyDirtyChange={vi.fn()}
        quickReplyDiscardVersion={1}
      />,
    );

    expect(screen.queryByText("Write a reply")).toBeNull();
  });

  it("shows the outbound citation and quoted body when expanding a quick reply", async () => {
    const getThread = vi.fn(async () => detail("Reply subject", "message-1"));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread },
      } as unknown as FluxmailDesktopApi,
    });
    const { container } = renderPane(summary());
    await screen.findByText("Reply subject");

    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    fireEvent.click(screen.getByRole("button", { name: "Show quoted message" }));

    expect(screen.getByText(/^On .+ sender@example\.com wrote:$/)).toBeTruthy();
    expect(container.querySelector(".quick-reply .quoted-reply-body")?.textContent).toBe(
      "Email body",
    );
  });

  it("leaves reply recipients to the engine when the headers are sendable", async () => {
    const send = vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" }));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => detail("Reply subject", "message-1")) },
        drafts: { send },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary());
    await screen.findByText("Reply subject");

    fireEvent.click(screen.getByRole("button", { name: "Reply" }));

    expect(screen.queryByRole("textbox", { name: "To" })).toBeNull();

    await writeReply("Thanks");
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() =>
      expect(send).toHaveBeenCalledWith(
        expect.objectContaining({ to: [], replyToMessageId: "message-1" }),
      ),
    );
  });

  it("does not stack Re: on a subject that already starts with a reply prefix", async () => {
    const send = vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" }));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => detail("[EXT] RE: Plans", "message-1")) },
        drafts: { send },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary());

    fireEvent.click(await screen.findByRole("button", { name: "Reply" }));
    await writeReply("Thanks");
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() =>
      expect(send).toHaveBeenCalledWith(expect.objectContaining({ subject: "[EXT] RE: Plans" })),
    );
  });

  it("does not stack Fwd: on a subject that already starts with a forward prefix", async () => {
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => detail("[EXT] Fwd: Plans", "message-1")) },
        attachments: {
          prepare: vi.fn(async () => []),
          release: vi.fn(async () => undefined),
          pick: vi.fn(async () => []),
        },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary());

    fireEvent.click(await screen.findByRole("button", { name: "Forward" }));

    expect(((await screen.findByLabelText("Subject")) as HTMLInputElement).value).toBe(
      "[EXT] Fwd: Plans",
    );
  });

  it("replies from the send-as address the message was sent to", async () => {
    const thread = detail("Alias subject", "message-1");
    thread.messages[0]!.to = [{ email: "team@example.com" }];
    const send = vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" }));
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: {
          sendAs: vi.fn(async () => [
            { email: "me@example.com", isPrimary: true },
            { email: "team@example.com", isPrimary: false },
          ]),
        },
        mail: { getThread: vi.fn(async () => thread) },
        drafts: { send },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    renderPane(summary());
    await screen.findByText("Alias subject");

    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    const from = (await screen.findByLabelText("From")) as HTMLSelectElement;
    expect(from.selectedOptions[0]?.textContent).toBe("team@example.com");

    fireEvent.change(from, { target: { value: "account-1:me@example.com" } });
    await writeReply("Thanks");
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() =>
      expect(send).toHaveBeenCalledWith(
        expect.objectContaining({ from: "me@example.com", replyToMessageId: "message-1" }),
      ),
    );
  });

  it("loads send-as addresses again after a failure when another conversation opens", async () => {
    const thread = detail("Alias subject", "message-1");
    const sendAs = vi
      .fn()
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValue([
        { email: "me@example.com", isPrimary: true },
        { email: "team@example.com", isPrimary: false },
      ]);
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs },
        mail: { getThread: vi.fn(async () => thread) },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    const { rerender } = renderPane(summary());
    await screen.findByText("Alias subject");
    await waitFor(() => expect(sendAs).toHaveBeenCalledOnce());

    rerender(
      <ReadingPane
        view="inbox"
        thread={summary({ id: "thread-2" })}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={vi.fn()}
        onQuickReplyDirtyChange={vi.fn()}
        undoSendDelaySeconds={0}
      />,
    );
    await screen.findByText("Alias subject");
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));

    expect(await screen.findByLabelText("From")).toBeTruthy();
    expect(sendAs).toHaveBeenCalledTimes(2);
  });

  it("names the recipients when a reply address is one Fluxmail cannot send to", async () => {
    const thread = detail("Payment receipt", "message-1");
    thread.messages[0]!.from = { name: "PayPal", email: "service@paypal.example" };
    thread.messages[0]!.replyTo = [{ name: "Richard Chu", email: "someone@gmail.c..." }];
    const send = vi.fn(async () => ({ id: "sent-message", threadId: "thread-1" }));
    const onError = vi.fn();
    Object.defineProperty(window, "fluxmail", {
      configurable: true,
      value: {
        accounts: { sendAs: async () => [] },
        mail: { getThread: vi.fn(async () => thread) },
        drafts: { send },
        analytics: { trackFeature: vi.fn(async () => undefined) },
      } as unknown as FluxmailDesktopApi,
    });
    render(
      <ReadingPane
        view="inbox"
        thread={summary()}
        labels={[]}
        allowPermanentDelete={false}
        onModify={vi.fn(async () => undefined)}
        onError={onError}
        onQuickReplyDirtyChange={vi.fn()}
        undoSendDelaySeconds={0}
      />,
    );
    await screen.findByText("Payment receipt");

    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    const to = (await screen.findByRole("textbox", { name: "To" })) as HTMLInputElement;

    expect(to.value).toBe("Richard Chu <someone@gmail.c...>");

    await writeReply("Thanks");
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    expect(onError).toHaveBeenCalledWith(
      "Fluxmail cannot send to the reply address on this message. Correct it and try again.",
    );
    expect(send).not.toHaveBeenCalled();

    fireEvent.change(to, { target: { value: "" } });
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(true);

    fireEvent.change(to, { target: { value: "Richard Chu <someone@gmail.com>" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() =>
      expect(send).toHaveBeenCalledWith(
        expect.objectContaining({
          to: [{ name: "Richard Chu", email: "someone@gmail.com" }],
          replyToMessageId: "message-1",
        }),
      ),
    );
  });
});

async function writeReply(text: string): Promise<void> {
  const paragraph = await waitFor(() => {
    const element = document.querySelector(".quick-reply .tiptap p");
    expect(element).not.toBeNull();
    return element!;
  });
  paragraph.textContent = text;
  await waitFor(() =>
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(
      false,
    ),
  );
}

interface PaneOptions {
  view?: "inbox" | "trash" | "scheduled";
  onModify?: (action: ModifyActionInput) => Promise<void>;
  quickReplyDiscardVersion?: number;
  allowPermanentDelete?: boolean;
  strict?: boolean;
  onDraftFinished?: () => void;
  onThreadLoaded?: (thread: ThreadSummary) => void;
  ref?: React.Ref<ReadingPaneHandle>;
}

const paneCallbacks = { onError: vi.fn(), onQuickReplyDirtyChange: vi.fn() };

function renderPane(thread: ThreadSummary, options: PaneOptions = {}) {
  const pane = paneElement(thread, options);
  return render(options.strict ? <StrictMode>{pane}</StrictMode> : pane);
}

function paneElement(thread: ThreadSummary, options: PaneOptions = {}) {
  return (
    <ReadingPane
      ref={options.ref}
      view={options.view ?? "inbox"}
      thread={thread}
      labels={[]}
      allowPermanentDelete={options.allowPermanentDelete ?? false}
      onModify={options.onModify ?? vi.fn(async () => undefined)}
      onError={paneCallbacks.onError}
      onQuickReplyDirtyChange={paneCallbacks.onQuickReplyDirtyChange}
      undoSendDelaySeconds={0}
      quickReplyDiscardVersion={options.quickReplyDiscardVersion}
      onDraftFinished={options.onDraftFinished}
      onThreadLoaded={options.onThreadLoaded}
    />
  );
}

function summary(overrides: Partial<ThreadSummary> = {}): ThreadSummary {
  return {
    id: "thread-1",
    accountId: "account-1",
    accountEmail: "me@example.com",
    subject: "First subject",
    senderName: "Sender",
    senderEmail: "sender@example.com",
    snippet: "Message",
    date: "2026-07-16T12:00:00Z",
    unread: false,
    starred: false,
    draft: false,
    hasAttachments: false,
    messageCount: 1,
    labels: [],
    folderRoles: ["inbox"],
    ...overrides,
  };
}

/** A saved reply body shaped like the one the send path writes back to the provider. */
function quotedDraftBody(reply: string, quoted: MailMessage): { html: string; text: string } {
  const citation = quotedReplyCitation(quoted);
  return {
    html:
      `<p>${reply}</p><div class="gmail_quote gmail_quote_container">` +
      `<div dir="ltr" class="gmail_attr">${citation}<br></div>` +
      '<blockquote class="gmail_quote"><table><tr><td><b>Receipt</b></td></tr></table>' +
      "</blockquote></div>",
    text: `${reply}\n\n${citation}\n> Receipt`,
  };
}

function threadWithMessages(subject: string, read: boolean[]): MailThread {
  const thread = detail(subject, "message-1");
  thread.messages = read.map((isRead, index) => ({
    ...thread.messages[0]!,
    id: `message-${index + 1}`,
    date: `2026-07-1${index + 1}T12:00:00Z`,
    flags: { read: isRead, starred: false, draft: false },
  }));
  return thread;
}

function shownMessageIds(): string[] {
  return [...document.querySelectorAll<HTMLElement>("[data-message-id]")].map(
    (card) => card.dataset.messageId!,
  );
}

function messageToggle(messageId: string): HTMLButtonElement {
  return document.querySelector<HTMLButtonElement>(
    `[data-message-id="${messageId}"] .message-header-toggle`,
  )!;
}

function messageToggleLabels(): Array<string | null> {
  return screen
    .getAllByRole("button", { name: /^(Collapse|Expand) message$/ })
    .map((button) => button.getAttribute("aria-label"));
}

function detail(subject: string, messageId: string): MailThread {
  return {
    id: "thread-1",
    accountId: "account-1",
    accountEmail: "me@example.com",
    subject,
    messages: [
      {
        id: messageId,
        threadId: "thread-1",
        accountId: "account-1",
        from: { email: "sender@example.com" },
        to: [{ email: "me@example.com" }],
        subject,
        date: "2026-07-16T12:00:00Z",
        flags: { read: true, starred: false, draft: false },
      },
    ],
  };
}

describe("keepDeliveredReplyCard", () => {
  function withPendingReply(): MailThread {
    const thread = detail("Subject", "original-message");
    thread.messages.push({
      ...thread.messages[0]!,
      id: "pending-message",
      draftId: "pending-draft",
      from: { email: "Me@example.com" },
      flags: { read: true, starred: false, draft: true },
    });
    return thread;
  }

  function delivered(before: MailThread, ...ids: string[]): MailThread {
    return {
      ...before,
      messages: [
        before.messages[0]!,
        ...ids.map((id) => ({
          ...before.messages[1]!,
          id,
          draftId: undefined,
          from: { email: "me@example.com" },
          flags: { read: true, starred: false, draft: false },
        })),
      ],
    };
  }

  it("gives the sent copy the pending copy's card", () => {
    const keys = new Map<string, string>();
    const before = withPendingReply();

    keepDeliveredReplyCard(keys, before, delivered(before, "sent-message"), "pending-draft");

    expect(keys.get("sent-message")).toBe("pending-message");
  });

  it("follows a card through earlier swaps", () => {
    const keys = new Map([["pending-message", "first-card"]]);
    const before = withPendingReply();

    keepDeliveredReplyCard(keys, before, delivered(before, "sent-message"), "pending-draft");

    expect(keys.get("sent-message")).toBe("first-card");
  });

  it("leaves cards alone when the match is unclear or the pending copy remains", () => {
    const keys = new Map<string, string>();
    const before = withPendingReply();

    keepDeliveredReplyCard(keys, before, delivered(before, "one", "two"), "pending-draft");
    keepDeliveredReplyCard(keys, before, before, "pending-draft");
    keepDeliveredReplyCard(keys, before, delivered(before, "sent-message"), "other-draft");

    expect(keys.size).toBe(0);
  });
});
