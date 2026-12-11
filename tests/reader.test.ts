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

function proxyRequests() {
  return posted.filter((message) => message.type === "proxy");
}

beforeEach(() => {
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
    expect(imageButton()).toMatchObject({ disabled: true, textContent: "Loading images…" });
    expect(loadsFromSender()).toBe(false);

    reader.relayed(request.requestId as number, { [IMAGE]: RELAYED });
    expect(imageButton()).toBeNull();
    expect(frameDocument()).toContain(` src="${RELAYED}"`);
    expect(loadsFromSender()).toBe(false);
    expect(frameDocument()).toContain("img-src data: blob: https://relay.fluxmail.test");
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
    ];
    return value;
  }

  it("lists files as buttons that ask the shell to save them, leaving out inline images", async () => {
    const reader = await loadReader();
    reader.render(payload({ thread: withAttachments() }));
    const buttons = [...document.querySelectorAll<HTMLButtonElement>("button.attachment")];
    expect(buttons.map((button) => button.textContent)).toEqual(["guide.pdf47 KB"]);
    buttons[0]!.click();
    expect(posted).toContainEqual({
      type: "save",
      messageId: "thread-1-message",
      attachmentId: "guide",
    });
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
