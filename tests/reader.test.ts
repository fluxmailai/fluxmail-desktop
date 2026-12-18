/** @vitest-environment jsdom */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MailThread } from "../src/shared/contracts";

const IMAGE = "https://images.invalid/welcome.png";
const RELAYED = "https://relay.fluxmail.test/i/welcome";

interface Payload {
  thread: MailThread;
  darkMode: boolean;
  blockRemoteImages: boolean;
  imageRelay: boolean;
  imageRelayAvailable: boolean;
  inlineImages?: Record<string, Record<string, string>>;
}

let posted: Array<Record<string, unknown>>;

function thread(id = "thread-1"): MailThread {
  return {
    id,
    accountId: "account-1",
    subject: "Welcome",
    messages: [
      {
        id: `${id}-message`,
        threadId: id,
        accountId: "account-1",
        subject: "Welcome",
        from: { name: "Fluxmail Team", email: "team@fluxmail.test" },
        to: [{ email: "john@acme.example.com" }],
        date: "2026-12-11T23:00:00.000Z",
        snippet: "Your desktop inbox is ready.",
        flags: { read: true, starred: false, draft: false },
        body: {
          html: `<p>Your desktop inbox is ready.</p><img src="https://tracker.invalid/pixel" width="1"><img src="${IMAGE}" width="320" height="180">`,
        },
      },
    ],
  } as unknown as MailThread;
}

function payload(overrides: Partial<Payload> = {}): Payload {
  return {
    thread: thread(),
    darkMode: false,
    blockRemoteImages: true,
    imageRelay: true,
    imageRelayAvailable: true,
    ...overrides,
  };
}

async function loadReader() {
  vi.resetModules();
  await import("../src/reader/main");
  return window.fluxmailReader;
}

function frameDocument(): string {
  return document.querySelector<HTMLIFrameElement>("iframe.body")?.srcdoc ?? "";
}

/** Whether the frame would fetch the image from the sender: a real `src`, not `data-remote-src`. */
function loadsFromSender(): boolean {
  return frameDocument().includes(` src="${IMAGE}"`);
}

/** Whether the frame's CSP lets it fetch any https image. */
function allowsRemoteImages(): boolean {
  return /img-src[^;"]*https/.test(frameDocument());
}

function imageButton(): HTMLButtonElement | null {
  return document.querySelector<HTMLButtonElement>("button.remote-images");
}

/** Whether a message is waiting behind the image placeholder. */
function placeholderShown(): boolean {
  return Boolean(document.querySelector(".message-body.pending .body-placeholder"));
}

/** Writes each frame's message without firing `load`, as when its images are still loading. */
function parseFrames(): void {
  for (const frame of document.querySelectorAll<HTMLIFrameElement>("iframe.body")) {
    const frameDocument = frame.contentDocument!;
    frameDocument.open();
    frameDocument.write(frame.srcdoc);
    frameDocument.close();
  }
}

function proxyRequests() {
  return posted.filter((message) => message.type === "proxy");
}

/**
 * The real timers the reader started in a test, such as a message's wait for its images. One
 * still pending when the file ends fires after jsdom's `window` is gone and fails the run.
 */
let timers: number[];

beforeEach(() => {
  timers = [];
  const setTimeout = window.setTimeout.bind(window);
  vi.spyOn(window, "setTimeout").mockImplementation(((
    ...args: Parameters<typeof window.setTimeout>
  ) => {
    const timer = setTimeout(...args);
    timers.push(timer);
    return timer;
  }) as typeof window.setTimeout);
  posted = [];
  document.body.innerHTML = "";
  window.webkit = {
    messageHandlers: {
      fluxmail: { postMessage: (message: string) => posted.push(JSON.parse(message)) },
    },
  };
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  window.scrollTo = vi.fn();
});

afterEach(() => {
  for (const timer of timers) window.clearTimeout(timer);
  vi.unstubAllGlobals();
});

describe("reader remote images", () => {
  it("loads blocked images through relay URLs after the button is pressed", async () => {
    const reader = await loadReader();
    reader.render(payload());
    expect(proxyRequests()).toEqual([]);
    expect(loadsFromSender()).toBe(false);
    expect(allowsRemoteImages()).toBe(false);

    imageButton()!.click();
    const [request] = proxyRequests();
    expect(request).toMatchObject({ type: "proxy", urls: [IMAGE] });
    // The text already showed, so it stays while the relay signs the addresses.
    expect(imageButton()).toMatchObject({ disabled: true, textContent: "Loading images…" });
    expect(placeholderShown()).toBe(false);
    expect(loadsFromSender()).toBe(false);

    reader.relayed(request.requestId as number, { [IMAGE]: RELAYED });
    expect(placeholderShown()).toBe(false);
    expect(imageButton()).toBeNull();
    expect(frameDocument()).toContain(` src="${RELAYED}"`);
    expect(loadsFromSender()).toBe(false);
    expect(frameDocument()).toContain("img-src data: blob: https://relay.fluxmail.test");
  });

  it("waits behind a placeholder until images that load on their own have arrived", async () => {
    const reader = await loadReader();
    reader.render(payload({ blockRemoteImages: false }));
    // While the relay signs the addresses, there is no image button and no message without images.
    expect(imageButton()).toBeNull();
    expect(document.querySelector("iframe.body")).toBeNull();
    expect(placeholderShown()).toBe(true);

    const [request] = proxyRequests();
    reader.relayed(request.requestId as number, { [IMAGE]: RELAYED });
    expect(frameDocument()).toContain(` src="${RELAYED}"`);
    expect(placeholderShown()).toBe(true);

    loadFrames();
    expect(placeholderShown()).toBe(false);
  });

  it("shows the message after a while even if its images are still loading", async () => {
    vi.useFakeTimers();
    try {
      const reader = await loadReader();
      reader.render(payload({ blockRemoteImages: false, imageRelay: false }));
      expect(placeholderShown()).toBe(true);
      parseFrames();
      vi.advanceTimersByTime(50);
      expect(placeholderShown()).toBe(true);
      vi.advanceTimersByTime(1000);
      expect(placeholderShown()).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows the text without images when the relay is slow, then adds them", async () => {
    vi.useFakeTimers();
    try {
      const reader = await loadReader();
      const value = thread();
      value.messages[0]!.attachments = [
        { id: "guide", filename: "guide.pdf", mimeType: "application/pdf", sizeBytes: 48_213 },
      ];
      reader.render(payload({ blockRemoteImages: false, thread: value }));
      expect(placeholderShown()).toBe(true);
      // The message's files show while it waits.
      expect(document.querySelectorAll("button.attachment")).toHaveLength(1);

      vi.advanceTimersByTime(1000);
      expect(placeholderShown()).toBe(false);
      expect(imageButton()).toMatchObject({ disabled: true, textContent: "Loading images…" });
      expect(loadsFromSender()).toBe(false);

      const [request] = proxyRequests();
      reader.relayed(request.requestId as number, { [IMAGE]: RELAYED });
      expect(placeholderShown()).toBe(false);
      expect(frameDocument()).toContain(` src="${RELAYED}"`);
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows messages straight away while find is open", async () => {
    const reader = await loadReader();
    reader.render(payload({ blockRemoteImages: false, imageRelay: false }));
    expect(placeholderShown()).toBe(true);
    reader.find("ready");
    expect(placeholderShown()).toBe(false);
  });

  it("draws again a card that would have to move, rather than moving its frame", async () => {
    const reader = await loadReader();
    const base = thread().messages[0]!;
    const message = (id: string) => ({
      ...base,
      id,
      body: { text: `Message ${id}` },
      flags: { ...base.flags, read: false },
    });
    reader.render(payload({ thread: { ...thread(), messages: [message("a"), message("b")] } }));
    const frameOf = (id: string) => document.querySelector(`[data-message-id="${id}"] iframe.body`);
    const [a, b] = [frameOf("a"), frameOf("b")];

    reader.render(payload({ thread: { ...thread(), messages: [message("b"), message("a")] } }));
    expect(
      [...document.querySelectorAll<HTMLElement>("section.message")].map(
        (section) => section.dataset.messageId,
      ),
    ).toEqual(["b", "a"]);
    expect(frameOf("b")).toBe(b);
    expect(frameOf("a")).not.toBe(a);
  });

  it("keeps the frames of messages that didn't change when another message's images arrive", async () => {
    const reader = await loadReader();
    const base = thread().messages[0]!;
    const messages = [
      {
        ...base,
        id: "plain",
        body: { text: "No pictures here" },
        flags: { ...base.flags, read: false },
      },
      { ...base, id: "pictures", flags: { ...base.flags, read: false } },
    ];
    reader.render(payload({ blockRemoteImages: false, thread: { ...thread(), messages } }));
    const plain = document.querySelector('[data-message-id="plain"] iframe.body');
    expect(plain).not.toBeNull();

    const [request] = proxyRequests();
    reader.relayed(request.requestId as number, { [IMAGE]: RELAYED });
    expect(document.querySelector('[data-message-id="plain"] iframe.body')).toBe(plain);
    expect(
      document.querySelector<HTMLIFrameElement>('[data-message-id="pictures"] iframe.body')?.srcdoc,
    ).toContain(` src="${RELAYED}"`);
    expect(document.querySelectorAll("section.message")).toHaveLength(2);
  });

  it("keeps images blocked when the relay fails", async () => {
    const reader = await loadReader();
    reader.render(payload({ blockRemoteImages: false }));
    const [request] = proxyRequests();
    expect(request).toMatchObject({ urls: [IMAGE] });

    reader.relayed(request.requestId as number, null);
    expect(imageButton()).toMatchObject({ disabled: false, textContent: "Load remote images" });
    expect(loadsFromSender()).toBe(false);
    expect(frameDocument()).not.toContain(RELAYED);
  });

  it("never loads images from the sender when the relay is on but unavailable", async () => {
    const reader = await loadReader();
    reader.render(payload({ blockRemoteImages: false, imageRelayAvailable: false }));
    expect(proxyRequests()).toEqual([]);
    expect(imageButton()).toMatchObject({
      disabled: true,
      textContent: "Image relay unavailable",
    });
    expect(loadsFromSender()).toBe(false);
    expect(allowsRemoteImages()).toBe(false);
  });

  it("loads images directly only when the relay is off", async () => {
    const reader = await loadReader();
    reader.render(payload({ blockRemoteImages: false, imageRelay: false }));
    expect(proxyRequests()).toEqual([]);
    expect(imageButton()).toBeNull();
    expect(loadsFromSender()).toBe(true);
  });

  it("ignores relay answers for a conversation that is no longer open", async () => {
    const reader = await loadReader();
    reader.render(payload({ blockRemoteImages: false }));
    const [request] = proxyRequests();
    reader.render(payload({ thread: thread("thread-2"), imageRelayAvailable: false }));
    reader.relayed(request.requestId as number, { [IMAGE]: RELAYED });
    expect(frameDocument()).not.toContain(RELAYED);
  });
});

/** A conversation of `count` messages, the first `unread` of the newest ones unread. */
function conversation(id: string, count: number, unread = 0): MailThread {
  const base = thread(id).messages[0]!;
  const messages = Array.from({ length: count }, (_, index) => ({
    ...base,
    id: `${id}-${index}`,
    from: { name: `Sender ${index}`, email: `sender${index}@fluxmail.test` },
    body: { text: `Message ${index}` },
    flags: { read: index < count - unread, starred: false, draft: false },
  }));
  return { ...thread(id), messages } as MailThread;
}

/** The page's cards and count rows, as `expanded 3`, `collapsed 1` or `folded 4`. */
function conversationItems(): string[] {
  return [...document.querySelectorAll("section.message, button.folded-messages")].map((item) =>
    item.matches("button")
      ? `folded ${item.querySelector(".folded-messages-count")?.textContent}`
      : `${item.classList.contains("collapsed") ? "collapsed" : "expanded"} ${(item as HTMLElement).dataset.messageId?.split("-").at(-1)}`,
  );
}

function toggle(messageId: string): void {
  document
    .querySelector<HTMLButtonElement>(`[data-message-id="${messageId}"] .message-header-toggle`)!
    .click();
}

describe("reader folding", () => {
  it("collapses read messages and expands the newest and unread ones", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: conversation("short", 3) }));
    expect(conversationItems()).toEqual(["collapsed 0", "collapsed 1", "expanded 2"]);
    expect(document.querySelectorAll("iframe.body")).toHaveLength(1);

    toggle("short-0");
    expect(conversationItems()).toEqual(["expanded 0", "collapsed 1", "expanded 2"]);
    expect(document.querySelectorAll("iframe.body")).toHaveLength(2);
  });

  it("keeps unread messages expanded once the conversation is marked read", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: conversation("unread", 3, 2) }));
    expect(conversationItems()).toEqual(["collapsed 0", "expanded 1", "expanded 2"]);
    reader.render(payload({ thread: conversation("unread", 3) }));
    expect(conversationItems()).toEqual(["collapsed 0", "expanded 1", "expanded 2"]);
  });

  it("folds the middle of a long conversation behind a count row", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: conversation("long", 7) }));
    expect(conversationItems()).toEqual(["collapsed 0", "folded 4", "collapsed 5", "expanded 6"]);
    const row = document.querySelector<HTMLButtonElement>("button.folded-messages")!;
    expect(row.getAttribute("aria-label")).toBe("Show 4 collapsed messages");

    row.click();
    expect(conversationItems()).toEqual([
      "collapsed 0",
      "collapsed 1",
      "collapsed 2",
      "collapsed 3",
      "collapsed 4",
      "collapsed 5",
      "expanded 6",
    ]);
    expect(document.activeElement).toBe(
      document.querySelector('[data-message-id="long-1"] .message-header-toggle'),
    );

    // Rendering again, as when images load, keeps the revealed messages and the reader's toggles.
    toggle("long-3");
    reader.render(payload({ thread: conversation("long", 7) }));
    expect(conversationItems()).toEqual([
      "collapsed 0",
      "collapsed 1",
      "collapsed 2",
      "expanded 3",
      "collapsed 4",
      "collapsed 5",
      "expanded 6",
    ]);
  });

  it("starts each conversation folded afresh", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: conversation("long", 7) }));
    document.querySelector<HTMLButtonElement>("button.folded-messages")!.click();
    reader.render(payload({ thread: conversation("other", 7) }));
    expect(conversationItems()).toEqual(["collapsed 0", "folded 4", "collapsed 5", "expanded 6"]);
  });

  it("leaves a single collapsed message in the middle unfolded", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: conversation("four", 4) }));
    expect(conversationItems()).toEqual([
      "collapsed 0",
      "collapsed 1",
      "collapsed 2",
      "expanded 3",
    ]);
  });
});

/** Loads each frame's document as WebKit would, since jsdom doesn't load `srcdoc`. */
function loadFrames(): void {
  for (const frame of document.querySelectorAll<HTMLIFrameElement>("iframe.body")) {
    const frameDocument = frame.contentDocument!;
    frameDocument.open();
    frameDocument.write(frame.srcdoc);
    frameDocument.close();
    frame.dispatchEvent(new Event("load"));
  }
}

/** A reply whose plain-text body quotes the message before it. */
function quotingThread(id: string, subjects: string[]): MailThread {
  const base = thread(id).messages[0]!;
  const messages = subjects.map((subject, index) => ({
    ...base,
    id: `${id}-${index}`,
    subject,
    body: { text: `Reply ${index}\n\nOn Monday someone wrote:\n> The plan\n> The budget` },
    flags: { read: false, starred: false, draft: false },
  }));
  return { ...thread(id), subject: subjects[0], messages } as MailThread;
}

function quoteButtons(): boolean[] {
  return [...document.querySelectorAll<HTMLButtonElement>("button.quoted-history")].map(
    (button) => !button.hidden,
  );
}

describe("reader quoted history", () => {
  it("hides quoted history after the first message behind a button, except when forwarded", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: quotingThread("quotes", ["Plan", "Re: Plan", "Fwd: Plan"]) }));
    loadFrames();
    expect(quoteButtons()).toEqual([false, true, false]);

    document.querySelectorAll<HTMLButtonElement>("button.quoted-history")[1]!.click();
    expect(quoteButtons()).toEqual([false, false, false]);
  });
});

describe("reader find", () => {
  function findReports() {
    return posted.filter((message) => message.type === "find");
  }

  it("counts matches across messages, steps through them and shows every message", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: quotingThread("find", ["Plan", "Re: Plan", "Re: Plan"]) }));
    loadFrames();
    expect(quoteButtons()).toEqual([false, true, true]);

    reader.find("budget");
    loadFrames();
    // Each message has the word once, in its quote, which find opens.
    expect(quoteButtons()).toEqual([false, false, false]);
    expect(findReports().at(-1)).toEqual({ type: "find", total: 3, active: 0 });
    reader.findStep(-1);
    expect(findReports().at(-1)).toEqual({ type: "find", total: 3, active: 2 });
    const active = [...document.querySelectorAll<HTMLIFrameElement>("iframe.body")].map(
      (frame) => frame.contentDocument!.querySelectorAll("mark.active").length,
    );
    expect(active).toEqual([0, 0, 1]);

    reader.find("budgets");
    expect(findReports().at(-1)).toEqual({ type: "find", total: 0, active: 0 });
    reader.find("plan");
    expect(findReports().at(-1)).toMatchObject({ total: 3 });
  });

  it("collapses again when find closes, keeping open the quote it stepped into", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: quotingThread("close", ["Plan", "Re: Plan", "Re: Plan"]) }));
    loadFrames();
    reader.find("budget");
    loadFrames();
    reader.findStep(1);
    reader.find("");
    loadFrames();
    expect(findReports().at(-1)).toEqual({ type: "find", total: 0, active: 0 });
    expect(quoteButtons()).toEqual([false, false, true]);
    expect(document.querySelectorAll("mark")).toHaveLength(0);
  });

  it("folds nothing while find is open", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: conversation("long", 7) }));
    reader.find("message");
    expect(conversationItems()).toEqual(
      Array.from({ length: 7 }, (_, index) => `expanded ${index}`),
    );
    reader.find("");
    expect(conversationItems()).toEqual(["collapsed 0", "folded 4", "collapsed 5", "expanded 6"]);
  });
});

describe("reader scrolling", () => {
  it("scrolls to the top only when another conversation opens", async () => {
    const reader = await loadReader();
    reader.render(payload());
    expect(window.scrollTo).toHaveBeenCalledTimes(1);
    reader.setDarkMode(true);
    imageButton()!.click();
    expect(window.scrollTo).toHaveBeenCalledTimes(1);
    reader.render(payload({ thread: thread("thread-2") }));
    expect(window.scrollTo).toHaveBeenCalledTimes(2);
  });

  it("resizes a message frame when its email grows, even with html pinned to the frame", async () => {
    const observed: Element[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe(target: Element) {
          observed.push(target);
        }
        disconnect() {}
      },
    );
    const reader = await loadReader();
    reader.render(payload());
    loadFrames();
    const frame = document.querySelector<HTMLIFrameElement>("iframe.body")!;
    // Images that arrive later grow the email's root, and a sender's `html{height:100%}` keeps the
    // frame's document element the same size, so the root itself must be watched.
    expect(observed).toContain(frame.contentDocument!.getElementById("email-root"));
  });
});

describe("reader theme", () => {
  it("gives the avatar and the image button dark colors in dark mode", async () => {
    const reader = await loadReader();
    const accent = () => document.documentElement.style.getPropertyValue("--accent-faint");
    reader.render(payload({ darkMode: true }));
    expect(accent()).toBe("#2b3246");
    reader.setDarkMode(false);
    expect(accent()).toBe("#f0f3fc");
  });
});

describe("reader keyboard", () => {
  it("passes shortcut keys to the shell and keeps scrolling and copying in the message", async () => {
    await loadReader();
    const { forwardedKey } = await import("../src/reader/main");
    const key = (init: KeyboardEventInit) => forwardedKey(new KeyboardEvent("keydown", init));
    expect(key({ key: "j", code: "KeyJ" })).toEqual({
      type: "key",
      key: "j",
      code: "KeyJ",
      meta: false,
      ctrl: false,
      alt: false,
      shift: false,
    });
    expect(key({ key: "#", code: "Digit3", shiftKey: true })).toMatchObject({ shift: true });
    expect(key({ key: "k", code: "KeyK", metaKey: true })).toMatchObject({ meta: true });
    for (const kept of [
      { key: "ArrowDown" },
      { key: " " },
      { key: "PageDown" },
      { key: "Shift", shiftKey: true },
      { key: "c", metaKey: true },
      { key: "a", metaKey: true },
      { key: "j", isComposing: true },
    ]) {
      expect(key(kept)).toBeUndefined();
    }
  });

  it("keeps Enter on a message header and forwards it elsewhere", async () => {
    const reader = await loadReader();
    reader.render(payload());
    const { forwardedKey } = await import("../src/reader/main");
    const enter = (target: Element) => {
      let forwarded: unknown;
      target.addEventListener(
        "keydown",
        (event) => (forwarded = forwardedKey(event as KeyboardEvent)),
        {
          once: true,
        },
      );
      target.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
      return forwarded;
    };
    expect(enter(document.querySelector(".message-header-toggle")!)).toBeUndefined();
    expect(enter(document.querySelector(".message-header")!)).toMatchObject({ key: "Enter" });
  });

  it("posts a forwarded key and keeps the page from handling it", async () => {
    await loadReader();
    const event = new KeyboardEvent("keydown", { key: "e", code: "KeyE", cancelable: true });
    document.dispatchEvent(event);
    expect(posted).toContainEqual(expect.objectContaining({ type: "key", key: "e" }));
    expect(event.defaultPrevented).toBe(true);
  });
});

describe("reader context menu", () => {
  it("keeps WebKit's menu only on a selection, a link or an image", async () => {
    await loadReader();
    const { keepsContextMenu } = await import("../src/reader/main");
    document.body.insertAdjacentHTML(
      "beforeend",
      '<p id="plain">Plain text</p><a id="link" href="https://example.com"><span>Link</span></a><img id="image" alt="">',
    );
    const menuOn = (element: Element) => {
      const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
      element.dispatchEvent(event);
      return { kept: keepsContextMenu(event), prevented: event.defaultPrevented };
    };
    const plain = document.getElementById("plain")!;
    window.getSelection()?.removeAllRanges();
    expect(menuOn(plain)).toEqual({ kept: false, prevented: true });
    expect(menuOn(document.querySelector("#link span")!)).toEqual({ kept: true, prevented: false });
    expect(menuOn(document.getElementById("image")!)).toEqual({ kept: true, prevented: false });
    window.getSelection()?.selectAllChildren(plain);
    expect(menuOn(plain)).toEqual({ kept: true, prevented: false });
    window.getSelection()?.removeAllRanges();
  });
});

describe("reader attachments", () => {
  function withAttachments(): MailThread {
    const value = thread();
    value.messages[0]!.body = {
      html: '<p>Mark:</p><img src="cid:mark@studio.test" alt="Mark">',
    };
    value.messages[0]!.attachments = [
      {
        id: "mark",
        filename: "mark.png",
        mimeType: "image/png",
        sizeBytes: 140,
        contentId: "mark@studio.test",
        disposition: "inline",
      },
      { id: "guide", filename: "guide.pdf", mimeType: "application/pdf", sizeBytes: 48_213 },
      { id: "notes", filename: "notes.txt", mimeType: "text/plain", sizeBytes: 128 },
    ];
    return value;
  }

  it("lists files as buttons, leaving out inline images", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: withAttachments() }));
    const buttons = [...document.querySelectorAll<HTMLButtonElement>("button.attachment")];
    expect(buttons.map((button) => button.textContent)).toEqual([
      "guide.pdf47 KB",
      "notes.txt128 B",
    ]);
    expect(buttons.map((button) => button.title)).toEqual(["Open guide.pdf", "Save notes.txt"]);
  });

  it("asks the shell to preview a PDF and to save any other file", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: withAttachments() }));
    const [pdf, notes] = document.querySelectorAll<HTMLButtonElement>("button.attachment");
    pdf!.click();
    notes!.click();
    expect(posted).toContainEqual({
      type: "preview",
      messageId: "thread-1-message",
      attachmentId: "guide",
    });
    expect(posted).toContainEqual({
      type: "save",
      messageId: "thread-1-message",
      attachmentId: "notes",
    });
    expect(posted).not.toContainEqual(
      expect.objectContaining({ type: "save", attachmentId: "guide" }),
    );
  });

  it("previews PDFs and images by type, or by name when they arrive as generic data", async () => {
    const { previewKind } = await import("../src/reader/main");
    const kind = (filename: string, mimeType: string) => previewKind({ filename, mimeType });
    expect(kind("guide", "application/pdf")).toBe("pdf");
    expect(kind("guide", "Application/PDF; name=guide")).toBe("pdf");
    expect(kind("Scan.PDF", "application/octet-stream")).toBe("pdf");
    expect(kind(" scan.pdf ", "")).toBe("pdf");
    expect(kind("mark.png", "image/png")).toBe("image");
    expect(kind("photo", "IMAGE/JPEG")).toBe("image");
    expect(kind("Photo.JPG", "application/octet-stream")).toBe("image");
    expect(kind("loop.gif", "")).toBe("image");
    expect(kind("drawing.svg", "image/svg+xml")).toBeUndefined();
    expect(kind("photo.heic", "image/heic")).toBeUndefined();
    expect(kind("notes.pdf.zip", "application/zip")).toBeUndefined();
    expect(kind("constructor", "toString")).toBeUndefined();
  });

  it("shows a cid image once the shell has loaded it", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: withAttachments() }));
    expect(frameDocument()).not.toContain("data:image/png");
    const data = "data:image/png;base64,iVBORw0KGgo=";
    reader.render(
      payload({
        thread: withAttachments(),
        inlineImages: { "thread-1-message": { "mark@studio.test": data } },
      }),
    );
    expect(frameDocument()).toContain(`src="${data}"`);
  });

  it("sizes files as the Electron reading pane does", async () => {
    await loadReader();
    const { formatBytes } = await import("../src/reader/main");
    expect([formatBytes(128), formatBytes(48_213), formatBytes(3_500_000)]).toEqual([
      "128 B",
      "47 KB",
      "3.3 MB",
    ]);
  });
});

describe("reader links", () => {
  it("sandboxes each message frame so a clicked link reaches the shell and nothing else runs", async () => {
    const reader = await loadReader();
    reader.render(payload());
    const frame = document.querySelector<HTMLIFrameElement>("iframe.body")!;
    // The web view's navigation delegate only hears of a mailto click when the sandbox lets the
    // frame navigate to custom protocols. It cancels every navigation that isn't to `about:`.
    expect(frame.getAttribute("sandbox")?.split(" ").sort()).toEqual([
      "allow-same-origin",
      "allow-top-navigation-to-custom-protocols",
    ]);
  });
});

describe("reader header", () => {
  it("shows each recipient's address after their name", async () => {
    const reader = await loadReader();
    const shown = thread();
    shown.messages[0]!.to = [
      { name: "Richard Chu", email: "richard@example.test" },
      { email: "team@example.test" },
      { name: "'OPS@example.test'", email: "ops@example.test" },
      { name: "Chu, Richard", email: "chu@example.test" },
      { name: "Front desk", email: "" },
    ];
    reader.render(payload({ thread: shown }));
    const line = document.querySelector<HTMLElement>(".message-header .to")!;
    const expected =
      'to Richard Chu <richard@example.test>, team@example.test, ops@example.test, "Chu, Richard" <chu@example.test>, Front desk';
    expect(line.textContent).toBe(expected);
    expect(line.title).toBe(expected);
  });

  it("shows the subject with a chip for each label, and a chip click asks to remove its label", async () => {
    document.body.innerHTML =
      '<header id="conversation-title" hidden></header><main id="conversation"></main>';
    const reader = await loadReader();
    reader.setHeader({ subject: "Renewal", labels: ["Customers/Globex", "Finance"] });
    const title = document.getElementById("conversation-title")!;
    expect(title.hidden).toBe(false);
    expect(title.querySelector("h1")?.textContent).toBe("Renewal");
    const chips = [...title.querySelectorAll<HTMLButtonElement>(".label-chip")];
    expect(chips.map((chip) => chip.textContent)).toEqual(["Customers/Globex", "Finance"]);
    expect(chips[1]!.title).toBe("Remove Finance");

    chips[1]!.click();
    expect(posted).toContainEqual({ type: "removeLabel", label: "Finance" });

    reader.setHeader(null);
    expect(title.hidden).toBe(true);
    expect(title.childElementCount).toBe(0);
  });
});
