/**
 * Renders a conversation inside the GPUI shell's WKWebView. The shell injects this script into
 * an empty page and calls `window.fluxmailReader.render(payload)` with the thread to show.
 *
 * Each message body goes through the Electron reading pane's `buildEmailDocument`, so it is
 * sanitized, themed and stripped of tracking pixels the same way, and is shown in a sandboxed
 * frame without scripts. Link clicks and other requests go back to the shell as messages.
 *
 * As in the Electron reading pane, read messages open collapsed to their header, the newest and
 * unread ones open expanded, and a long conversation folds runs of collapsed messages behind a
 * count row. Clicking a header or the row changes only that part of the page. Every message after
 * the first hides its quoted history behind a button, unless it was forwarded.
 *
 * Find in the conversation highlights matches with the Electron reading pane's
 * `highlightEmailMatches`. While it is open, every message shows expanded with its quotes open,
 * and the page reports the number of matches to the shell.
 */
import type { AttachmentInfo, MailMessage, MailThread, ReceivedAddress } from "../shared/contracts";
import {
  applyContentScaling,
  buildEmailDocument,
  FIND_MATCH_ATTRIBUTE,
  hasRemoteImages,
  highlightEmailMatches,
  setQuotedHistoryVisibility,
  textToHtml,
} from "../renderer/components/EmailHtml";
import {
  foldableMessageIds,
  MIN_FOLDED_MESSAGES,
  NO_MESSAGE_IDS,
  withUnreadMessageIds,
} from "../renderer/conversation-folding";
import {
  isForwardedSubject,
  isReplySubject,
  QUOTED_HISTORY_ATTRIBUTE,
} from "../renderer/email/quoted-reply";
import { linkMessage, type LinkMessage } from "../renderer/email/link-message";
import { collectRemoteImageUrls } from "../renderer/email/remote-images";
import { attachOverlayScrollbar } from "../renderer/web-view-scrollbar";

interface RenderPayload {
  thread: MailThread;
  darkMode: boolean;
  blockRemoteImages: boolean;
  /** The saved "load images through the relay" preference. */
  imageRelay: boolean;
  /** Whether the license includes the relay. */
  imageRelayAvailable: boolean;
  /** `cid:` images the shell has loaded: data URLs by content ID, by message ID. */
  inlineImages?: Record<string, Record<string, string>>;
}

/** Remote images for one message, as in the Electron reading pane's `EmailHtml`. */
type RemoteImages =
  | { status: "blocked" }
  | { status: "loading"; requestId: number }
  | { status: "loaded"; relayUrls?: Record<string, string> };

type ShellMessage =
  | LinkMessage
  | { type: "proxy"; requestId: number; urls: string[] }
  | { type: "ready"; threadId: string }
  | { type: "error"; message: string }
  | { type: "save"; messageId: string; attachmentId: string }
  /** The user clicked a PDF or an image, which the shell shows in a dialog. */
  | { type: "preview"; messageId: string; attachmentId: string }
  /** The user clicked a label chip to take the label off the conversation. */
  | { type: "removeLabel"; label: string }
  /** What the page shows, for the shell's demos. */
  | { type: "log"; text: string }
  /** How many matches find shows, and which of them is current. */
  | { type: "find"; total: number; active: number }
  | ShellKey;

/** A key press for the shell's shortcuts. `code` names the physical key, as in `KeyboardEvent`. */
export interface ShellKey {
  type: "key";
  key: string;
  code: string;
  meta: boolean;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
}

/** Keys a message keeps for itself: scrolling, moving between links, and selecting or copying. */
const MESSAGE_KEYS = new Set([
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "PageUp",
  "PageDown",
  "Home",
  "End",
  " ",
  "Tab",
  "Shift",
  "Meta",
  "Control",
  "Alt",
  "CapsLock",
]);

/**
 * The key to hand to the shell, as the Electron reader forwards keys out of the email frame. Once
 * the reading pane has keyboard input, the shell sees no keys but these.
 */
export function forwardedKey(event: KeyboardEvent): ShellKey | undefined {
  if (event.isComposing || MESSAGE_KEYS.has(event.key)) return undefined;
  // Enter on a message header or a count row presses it, as Space does.
  const target = event.target as Element | null;
  if (event.key === "Enter" && typeof target?.closest === "function" && target.closest("button")) {
    return undefined;
  }
  const command = event.metaKey || event.ctrlKey;
  if (command && ["a", "c"].includes(event.key.toLowerCase())) return undefined;
  return {
    type: "key",
    key: event.key,
    code: event.code,
    meta: event.metaKey,
    ctrl: event.ctrlKey,
    alt: event.altKey,
    shift: event.shiftKey,
  };
}

function forwardKey(event: KeyboardEvent): void {
  const key = forwardedKey(event);
  if (!key) return;
  event.preventDefault();
  post(key);
}

/**
 * Whether WebKit's context menu has anything useful here. Like the Electron app's menu, it does on
 * a selection, a link or an image. Elsewhere it would only offer Reload and Back.
 */
export function keepsContextMenu(event: MouseEvent): boolean {
  // The target can belong to a message frame, whose `Element` differs from this page's.
  const target = event.target as Element | null;
  if (typeof target?.closest === "function" && target.closest("a[href], img")) return true;
  const selection = target?.ownerDocument?.getSelection();
  return Boolean(selection && !selection.isCollapsed && selection.toString().trim());
}

function limitContextMenu(event: MouseEvent): void {
  if (!keepsContextMenu(event)) event.preventDefault();
}

declare global {
  interface Window {
    fluxmailReader: {
      render(payload: RenderPayload): void;
      setHeader(header: ConversationHeader | null): void;
      setDarkMode(dark: boolean): void;
      relayed(requestId: number, relayUrls: Record<string, string> | null): void;
      describe(): void;
      find(query: string): void;
      /** A link the user clicked in a message, which the shell's web view reports. */
      openLink(url: string): void;
      findStep(direction: 1 | -1): void;
    };
    webkit?: { messageHandlers?: { fluxmail?: { postMessage(message: string): void } } };
  }
}

/** The subject and the labels the shell shows chips for. */
interface ConversationHeader {
  subject: string;
  labels: string[];
}

const PALETTE = {
  light: {
    background: "#ffffff",
    ink: "#232323",
    muted: "#777777",
    hairline: "#ececec",
    accent: "#315ece",
    accentDeep: "#24469f",
    accentFaint: "#f0f3fc",
    placeholder: "#f2f2f2",
    placeholderShine: "rgba(255, 255, 255, 0.7)",
  },
  dark: {
    background: "#28292c",
    ink: "#eeeeee",
    muted: "#a0a0a0",
    hairline: "#3a3b3e",
    accent: "#6f91ed",
    accentDeep: "#aec0f5",
    accentFaint: "#2b3246",
    placeholder: "#323337",
    placeholderShine: "rgba(255, 255, 255, 0.05)",
  },
};

let current: RenderPayload | undefined;
/** Messages whose "Load remote images" button was pressed in the open conversation. */
const requestedImages = new Set<string>();
const remoteImages = new Map<string, { policy: string; state: RemoteImages }>();
let nextRequestId = 1;
/** Undoes what `attachFrame` set up for each frame on the page. */
const frameCleanups = new Map<HTMLIFrameElement, () => void>();
/** What each message card was drawn from, so `render` keeps a card that would come out the same. */
const renderKeys = new WeakMap<HTMLElement, string>();
/** Each message body's height while `render` replaces it, by message ID. */
let seedHeights = new Map<string, number>();
/** Messages in the open conversation whose text has shown, which never wait for images again. */
const revealed = new Set<string>();
/** The deadline of each message waiting for its images, by message ID. */
const holdTimers = new Map<string, number>();
/** Shows a waiting card's frame, for cards whose frame is already on the page. */
const revealers = new WeakMap<HTMLElement, () => void>();
/**
 * How long a message showing for the first time waits for the relay and its remote images
 * before it shows without the ones still loading. Those fade in as they arrive.
 */
const REVEAL_TIMEOUT_MS = 1000;

/** Starts the deadline of a message that waits for its images, once. */
function holdBack(messageId: string): void {
  if (holdTimers.has(messageId)) return;
  holdTimers.set(
    messageId,
    window.setTimeout(() => revealMessage(messageId), REVEAL_TIMEOUT_MS),
  );
}

/**
 * Shows a waiting message: its frame, or while the relay is still signing, its text without
 * images, which arrive once the relay answers.
 */
function revealMessage(messageId: string): void {
  if (revealed.has(messageId)) return;
  revealed.add(messageId);
  window.clearTimeout(holdTimers.get(messageId));
  const section = [...document.querySelectorAll<HTMLElement>("section.message")].find(
    (item) => item.dataset.messageId === messageId,
  );
  if (!section?.querySelector(".message-body.pending")) return;
  const reveal = revealers.get(section);
  if (reveal) reveal();
  else if (current) render(current);
}
/** Messages reported unread since the conversation opened, which stay expanded. */
let unreadIds: ReadonlySet<string> = NO_MESSAGE_IDS;
/** Messages the reader expanded or collapsed in the open conversation. */
const expandedOverrides = new Map<string, boolean>();
/** Messages folded behind a count row, chosen when the conversation opens. */
let foldedIds: ReadonlySet<string> = NO_MESSAGE_IDS;
let latestMessageId: string | undefined;
/** Messages whose quoted history the reader opened. */
const openQuotes = new Set<string>();
/** Each shown message's frame, by message ID. */
const frames = new Map<string, HTMLIFrameElement>();
/** What find looks for, or nothing while it is closed. */
let findQuery = "";
/** The current match, counted across the whole conversation. */
let activeFind = 0;
/** Matches in each message whose frame has loaded. */
const findCounts = new Map<string, number>();

function isExpanded(message: MailMessage): boolean {
  return (
    expandedOverrides.get(message.id) ??
    (message.id === latestMessageId || unreadIds.has(message.id))
  );
}

/** Find searches every message's whole body, so while it is open nothing is collapsed. */
function shownExpanded(message: MailMessage): boolean {
  return Boolean(findQuery) || isExpanded(message);
}

function unfold(messageIds: readonly string[]): void {
  if (!messageIds.some((id) => foldedIds.has(id))) return;
  foldedIds = new Set([...foldedIds].filter((id) => !messageIds.includes(id)));
}

/** The shell reads messages as JSON strings. */
function post(message: ShellMessage): void {
  window.webkit?.messageHandlers?.fluxmail?.postMessage(JSON.stringify(message));
}

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function addressLabel(address: ReceivedAddress): string {
  return address.name ? address.name : address.email;
}

/**
 * A recipient as `Name <email>`, as the compose fields write it: a name with a comma, semicolon
 * or quote is quoted so the list still reads as one recipient each. The address shows alone when
 * the name only repeats it, and the name alone when there's no address.
 */
function fullAddress(address: ReceivedAddress): string {
  const name = (address.name ?? "")
    .trim()
    .replace(/^(["'])(.*)\1$/, "$2")
    .trim();
  const email = address.email.trim();
  if (!name || name.toLowerCase() === email.toLowerCase()) return email;
  if (!email) return name;
  const shown = /[,;"]/.test(name) ? `"${name.replaceAll('"', '\\"')}"` : name;
  return `${shown} <${email}>`;
}

function formatDate(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    year: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

function applyTheme(dark: boolean): void {
  const palette = dark ? PALETTE.dark : PALETTE.light;
  const root = document.documentElement.style;
  root.setProperty("--background", palette.background);
  root.setProperty("--ink", palette.ink);
  root.setProperty("--muted", palette.muted);
  root.setProperty("--hairline", palette.hairline);
  root.setProperty("--accent", palette.accent);
  root.setProperty("--accent-deep", palette.accentDeep);
  root.setProperty("--accent-faint", palette.accentFaint);
  root.setProperty("--placeholder", palette.placeholder);
  root.setProperty("--placeholder-shine", palette.placeholderShine);
  document.documentElement.style.colorScheme = dark ? "dark" : "light";
}

function renderMessage(message: MailMessage, payload: RenderPayload): HTMLElement {
  const expanded = shownExpanded(message);
  const section = element("section", expanded ? "message" : "message collapsed");
  section.dataset.messageId = message.id;
  const header = element("header", "message-header");
  const toggle = element("button", "message-header-toggle");
  toggle.type = "button";
  toggle.setAttribute("aria-label", expanded ? "Collapse message" : "Expand message");
  toggle.setAttribute("aria-expanded", String(expanded));
  toggle.disabled = Boolean(findQuery);
  toggle.addEventListener("click", () => {
    expandedOverrides.set(message.id, !expanded);
    // A folded message the reader can toggle is on screen, so collapsing it keeps its card.
    unfold([message.id]);
    if (current) section.replaceWith(renderMessage(message, current));
  });
  header.append(toggle);
  const sender = message.from;
  const avatar = element("div", "avatar", (sender?.name || sender?.email || "?").slice(0, 1));
  const meta = element("div", "meta");
  const from = element("div", "from");
  from.append(element("strong", undefined, sender ? addressLabel(sender) : "Unknown sender"));
  if (sender?.name) from.append(element("span", "email", ` <${sender.email}>`));
  meta.append(from);
  if (message.to.length) {
    const to = element("div", "to", `to ${message.to.map(fullAddress).join(", ")}`);
    // A long list is cut to one line, as the sender line is, and shows in full on hover.
    to.title = to.textContent ?? "";
    meta.append(to);
  }
  header.append(avatar, meta, element("time", "date", formatDate(message.date)));
  section.append(header);
  if (!expanded) {
    renderKeys.set(section, renderKey(message, expanded));
    return section;
  }

  // As in the Electron reading pane, the first message shows in full, and so does a forwarded
  // one, which is what the sender wants read.
  const collapseQuotes =
    payload.thread.messages[0]?.id !== message.id && !isForwardedSubject(message.subject);
  const rawHtml =
    message.body?.html ||
    textToHtml(
      message.body?.text || message.snippet || "",
      collapseQuotes ? { reply: isReplySubject(message.subject) } : undefined,
    );
  const images = remoteImageState(message.id, rawHtml, payload);
  const loadImages = images.status === "loaded";
  const remote = hasRemoteImages(rawHtml);
  const body = element("div", "message-body");
  // A message drawn again, as when its images arrive, keeps its height until its new body is
  // laid out, so the page below it doesn't jump up and back.
  const height = seedHeights.get(message.id);
  const loading = images.status === "loading";
  // Until a message's text has shown in this conversation, it waits behind a placeholder while
  // the relay signs its image addresses and the images load, for REVEAL_TIMEOUT_MS at most, so
  // it appears whole rather than piece by piece. Text the reader has already seen never hides.
  // While find is open it scrolls to matches, which must be on screen.
  const holds = !revealed.has(message.id) && !findQuery && (loading || (loadImages && remote));
  if (holds) {
    holdBack(message.id);
    body.classList.add("pending");
    body.setAttribute("aria-busy", "true");
    if (height) body.style.minHeight = `${height}px`;
    body.append(placeholder());
  }
  let banner: { label: string; disabled: boolean } | undefined;
  if (!loadImages && remote && !holds) {
    const unavailable = payload.imageRelay && !payload.imageRelayAvailable;
    banner = {
      label: unavailable
        ? "Image relay unavailable"
        : loading
          ? "Loading images…"
          : "Load remote images",
      disabled: unavailable || loading,
    };
    const button = element("button", "remote-images", banner.label);
    button.type = "button";
    button.disabled = banner.disabled;
    button.addEventListener("click", () => {
      requestedImages.add(message.id);
      remoteImages.delete(message.id);
      if (current) render(current);
    });
    section.append(button);
  }
  const key = (holding: boolean, source: string) =>
    renderKey(message, expanded, JSON.stringify([source, banner, holding]));

  let source = "loading";
  if (!(holds && loading)) {
    const frame = element("iframe", "body");
    // Without allow-top-navigation-to-custom-protocols, WebKit drops a click on a mailto link in
    // the sandboxed frame before the web view's navigation delegate can hand it to the shell.
    frame.setAttribute("sandbox", "allow-same-origin allow-top-navigation-to-custom-protocols");
    frame.setAttribute("referrerpolicy", "no-referrer");
    frame.title = message.subject || "Message";
    frame.srcdoc = buildEmailDocument(
      rawHtml,
      payload.inlineImages?.[message.id] ?? {},
      loadImages,
      payload.darkMode,
      images.status === "loaded" ? images.relayUrls : undefined,
      collapseQuotes,
    );
    source = frame.srcdoc;
    frames.set(message.id, frame);
    const quotes = element("button", "quoted-history");
    quotes.type = "button";
    quotes.title = "Show quoted text";
    quotes.setAttribute("aria-label", "Show quoted text");
    quotes.innerHTML = ELLIPSIS;
    quotes.hidden = true;
    quotes.addEventListener("click", () => {
      openQuotes.add(message.id);
      showQuotes(message.id, frame, quotes);
    });
    if (holds) {
      // Showing the frame leaves the card as it would be drawn now, so `render` can keep it.
      revealers.set(section, () => {
        body.classList.remove("pending");
        body.removeAttribute("aria-busy");
        body.style.minHeight = "";
        renderKeys.set(section, key(false, frame.srcdoc));
      });
    } else {
      revealed.add(message.id);
      if (height) frame.style.height = `${height}px`;
    }
    watchFrame(
      frame,
      () => {
        attachFrame(frame);
        showQuotes(message.id, frame, quotes);
        if (findQuery) {
          highlightFrame(message.id, frame);
          updateFind();
        }
      },
      () => revealMessage(message.id),
    );
    body.prepend(frame);
    section.append(body, quotes);
  } else {
    section.append(body);
  }

  // As in the Electron reading pane, inline parts show in the body, not as files.
  const files = (message.attachments ?? []).filter(
    (attachment) => attachment.disposition !== "inline",
  );
  if (files.length) {
    const list = element("div", "attachments");
    for (const attachment of files) {
      const button = element("button", "attachment");
      button.type = "button";
      const preview = previewKind(attachment) !== undefined;
      button.title = `${preview ? "Open" : "Save"} ${attachment.filename}`;
      button.innerHTML = PAPERCLIP;
      button.append(
        element("span", "name", attachment.filename),
        element("small", "size", formatBytes(attachment.sizeBytes)),
      );
      button.addEventListener("click", () =>
        post({
          type: preview ? "preview" : "save",
          messageId: message.id,
          attachmentId: attachment.id,
        }),
      );
      list.append(button);
    }
    section.append(list);
  }
  renderKeys.set(section, key(holds, source));
  return section;
}

/** The row standing in for a run of folded messages. Clicking it shows their cards, collapsed. */
function renderFolded(messages: readonly MailMessage[], payload: RenderPayload): HTMLElement {
  const row = element("button", "folded-messages");
  row.type = "button";
  row.setAttribute("aria-label", `Show ${messages.length} collapsed messages`);
  row.append(
    element("span", "folded-messages-count", String(messages.length)),
    element("span", "folded-messages-label", "collapsed messages"),
  );
  row.addEventListener("click", () => {
    unfold(messages.map((message) => message.id));
    const cards = messages.map((message) => renderMessage(message, current ?? payload));
    row.replaceWith(...cards);
    cards[0]?.querySelector<HTMLElement>(".message-header-toggle")?.focus();
  });
  return row;
}

/** The cards and count rows for the open conversation, as the Electron reading pane lists them. */
function renderConversation(
  messages: readonly MailMessage[],
  payload: RenderPayload,
): HTMLElement[] {
  const items: HTMLElement[] = [];
  let run: MailMessage[] = [];
  const endRun = () => {
    if (run.length >= MIN_FOLDED_MESSAGES) items.push(renderFolded(run, payload));
    else for (const message of run) items.push(renderMessage(message, payload));
    run = [];
  };
  for (const message of messages) {
    if (foldedIds.has(message.id) && !shownExpanded(message)) {
      run.push(message);
      continue;
    }
    endRun();
    items.push(renderMessage(message, payload));
  }
  endRun();
  return items;
}

/** Shows the message's quoted history if the reader opened it or find is open, and the button. */
function showQuotes(messageId: string, frame: HTMLIFrameElement, button: HTMLElement): void {
  const frameDocument = frame.contentDocument;
  if (!frameDocument) return;
  const shown = openQuotes.has(messageId) || Boolean(findQuery);
  setQuotedHistoryVisibility(frameDocument, shown);
  button.hidden = shown || !frameDocument.querySelector(`[${QUOTED_HISTORY_ATTRIBUTE}]`);
}

/** Lucide's ellipsis, as on the Electron app's quoted text button. */
const ELLIPSIS =
  '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/></svg>';

/** Lucide's paperclip, as on the Electron app's attachment buttons. */
const PAPERCLIP =
  '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.379 8.551a6 6 0 1 0 8.485 8.485l8.379-8.551"/></svg>';

const PREVIEW_TYPES = new Map<string, "pdf" | "image">([
  ["application/pdf", "pdf"],
  ["image/png", "image"],
  ["image/jpeg", "image"],
  ["image/jpg", "image"],
  ["image/pjpeg", "image"],
  ["image/gif", "image"],
  ["image/webp", "image"],
  ["image/bmp", "image"],
  ["image/x-ms-bmp", "image"],
  ["image/tiff", "image"],
]);
const PREVIEW_EXTENSIONS = new Map<string, "pdf" | "image">([
  ["pdf", "pdf"],
  ["png", "image"],
  ["jpg", "image"],
  ["jpeg", "image"],
  ["gif", "image"],
  ["webp", "image"],
  ["bmp", "image"],
  ["tif", "image"],
  ["tiff", "image"],
]);

/**
 * What the shell previews instead of saving: a PDF, or an image in a format it can draw, by the
 * file's type, or by its name when the sender's mail app sent it as generic data. SVG isn't one,
 * since a drawing can point at other files. Matches `preview_kind` in
 * `native/src/app/preview.rs`.
 */
export function previewKind(
  attachment: Pick<AttachmentInfo, "filename" | "mimeType">,
): "pdf" | "image" | undefined {
  const type = attachment.mimeType.split(";")[0]!.trim().toLowerCase();
  const extension = /\.([^.]+)$/.exec(attachment.filename.trim().toLowerCase())?.[1] ?? "";
  return PREVIEW_TYPES.get(type) ?? PREVIEW_EXTENSIONS.get(extension);
}

/** Matches `formatBytes` in the Electron reading pane. */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/**
 * Decides whether a message's remote images load, and through what. With the relay on, images
 * only load through relay URLs the shell asks the mail service to sign; if the relay is
 * unavailable or signing fails, they stay blocked rather than loading from the sender.
 */
function remoteImageState(
  messageId: string,
  rawHtml: string,
  payload: RenderPayload,
): RemoteImages {
  const policy = `${payload.blockRemoteImages}:${payload.imageRelay}:${payload.imageRelayAvailable}`;
  const saved = remoteImages.get(messageId);
  if (saved?.policy === policy) return saved.state;
  let state: RemoteImages;
  if (payload.blockRemoteImages && !requestedImages.has(messageId)) state = { status: "blocked" };
  else if (!payload.imageRelay) state = { status: "loaded" };
  else if (!payload.imageRelayAvailable) state = { status: "blocked" };
  else {
    const urls = collectRemoteImageUrls(rawHtml);
    if (!urls.length) state = { status: "loaded", relayUrls: {} };
    else {
      const requestId = nextRequestId++;
      state = { status: "loading", requestId };
      post({ type: "proxy", requestId, urls });
    }
  }
  remoteImages.set(messageId, { policy, state });
  return state;
}

function relayed(requestId: number, relayUrls: Record<string, string> | null): void {
  for (const [messageId, saved] of remoteImages) {
    if (saved.state.status !== "loading" || saved.state.requestId !== requestId) continue;
    saved.state = relayUrls ? { status: "loaded", relayUrls } : { status: "blocked" };
    if (!relayUrls) requestedImages.delete(messageId);
    if (current) render(current);
    return;
  }
}

/**
 * Calls `ready` once the frame's message is parsed and can be measured, which is before its
 * images load, and `loaded` once they have.
 */
function watchFrame(frame: HTMLIFrameElement, ready: () => void, loaded: () => void): void {
  let parsed = false;
  const check = () => {
    if (parsed) return true;
    const frameDocument = frame.contentDocument;
    // Until the srcdoc document replaces it, the frame holds an empty about:blank document.
    if (!frameDocument?.getElementById("email-root") || frameDocument.readyState === "loading") {
      return false;
    }
    parsed = true;
    ready();
    return true;
  };
  // A frame `render` built but didn't keep is never on the page, so the first check stops.
  const poll = () => {
    if (frame.isConnected && !check()) requestAnimationFrame(poll);
  };
  requestAnimationFrame(poll);
  frame.addEventListener("load", () => {
    if (check()) loaded();
  });
}

/** The placeholder a message shows while its images are on their way. */
function placeholder(): HTMLElement {
  const node = element("div", "body-placeholder");
  node.setAttribute("aria-hidden", "true");
  for (const shape of ["image", "line", "line", "line short"]) node.append(element("span", shape));
  return node;
}

function renderKey(message: MailMessage, expanded: boolean, body = ""): string {
  return JSON.stringify([message, expanded, Boolean(findQuery), body]);
}

const FADING_ATTRIBUTE = "data-fluxmail-fading";
/** How long images wait to fade in before they show however far they have loaded. */
const FADE_LIMIT_MS = 3000;

/**
 * Fades in the frame's images that are still loading as each arrives, instead of popping in.
 * WebKit runs no listeners inside a frame without scripts, even the reader's, so this checks the
 * images on each animation frame until they are all in.
 */
function fadeInImages(frame: HTMLIFrameElement, frameDocument: Document): void {
  let loading = [...frameDocument.images].filter(
    (image) => image.getAttribute("src") && !image.complete,
  );
  if (!loading.length) return;
  const style = frameDocument.createElement("style");
  style.textContent = `img[${FADING_ATTRIBUTE}]{transition:opacity 200ms ease}img[${FADING_ATTRIBUTE}="pending"]{opacity:0!important}@media (prefers-reduced-motion:reduce){img[${FADING_ATTRIBUTE}]{transition:none}}`;
  frameDocument.head.append(style);
  for (const image of loading) image.setAttribute(FADING_ATTRIBUTE, "pending");
  const started = performance.now();
  const check = () => {
    if (!frame.isConnected) return;
    // An image that hasn't finished by then, such as a lazy one below the fold, shows as it is.
    const late = performance.now() - started > FADE_LIMIT_MS;
    loading = loading.filter((image) => {
      if (!image.complete && !late) return true;
      image.setAttribute(FADING_ATTRIBUTE, "shown");
      window.setTimeout(() => image.removeAttribute(FADING_ATTRIBUTE), 250);
      return false;
    });
    if (loading.length) requestAnimationFrame(check);
  };
  requestAnimationFrame(check);
}

function attachFrame(frame: HTMLIFrameElement): void {
  const frameDocument = frame.contentDocument;
  if (!frameDocument || frameCleanups.has(frame)) return;
  fadeInImages(frame, frameDocument);
  const root = frameDocument.getElementById("email-root");
  const resize = () => {
    const scale = applyContentScaling(frameDocument, frame.clientWidth);
    const height = root
      ? Math.max(root.scrollHeight, root.offsetHeight) * scale
      : frameDocument.documentElement.scrollHeight;
    frame.style.height = `${Math.max(40, Math.ceil(height))}px`;
  };
  resize();
  const observer = new ResizeObserver(() => requestAnimationFrame(resize));
  // The email's root, since that is what `resize` measures. A sender stylesheet can pin `html` to
  // the frame's height, and then images that arrive after this measure, which add height to the
  // root alone, would leave the frame short and its end out of reach.
  if (root) observer.observe(root);
  observer.observe(frameDocument.documentElement);
  observer.observe(frame);
  frameDocument.addEventListener("load", resize, true);
  const openLink = (event: MouseEvent) => {
    const link = (event.target as Element | null)?.closest("a");
    if (!link) return;
    event.preventDefault();
    const href = link.getAttribute("href");
    if (href) post(linkMessage(href));
  };
  frameDocument.addEventListener("click", openLink);
  frameDocument.addEventListener("keydown", forwardKey);
  frameDocument.addEventListener("contextmenu", limitContextMenu);
  frameCleanups.set(frame, () => {
    observer.disconnect();
    frameDocument.removeEventListener("click", openLink);
    frameDocument.removeEventListener("keydown", forwardKey);
    frameDocument.removeEventListener("contextmenu", limitContextMenu);
  });
}

function render(payload: RenderPayload): void {
  const opened = current?.thread.id !== payload.thread.id;
  const messages = payload.thread.messages;
  if (opened) {
    requestedImages.clear();
    remoteImages.clear();
    unreadIds = NO_MESSAGE_IDS;
    expandedOverrides.clear();
    openQuotes.clear();
    revealed.clear();
    for (const timer of holdTimers.values()) window.clearTimeout(timer);
    holdTimers.clear();
    findQuery = "";
  }
  const root = document.getElementById("conversation") ?? document.body;
  seedHeights = new Map();
  if (!opened) {
    for (const section of root.querySelectorAll<HTMLElement>("section.message")) {
      const body = section.querySelector<HTMLElement>(":scope > .message-body");
      if (body?.offsetHeight) seedHeights.set(section.dataset.messageId!, body.offsetHeight);
    }
  }
  frames.clear();
  current = payload;
  applyTheme(payload.darkMode);
  unreadIds = withUnreadMessageIds(unreadIds, messages);
  latestMessageId = messages.at(-1)?.id;
  if (opened) foldedIds = foldableMessageIds(messages, isExpanded);
  // The first message and the two newest keep their cards even when the conversation changed
  // since the fold was chosen. Once shown, they stay shown.
  unfold([...messages.slice(0, 1), ...messages.slice(-2)].map((message) => message.id));
  const items = renderConversation(messages, payload);
  seedHeights = new Map();
  const kept = opened ? new Set<HTMLElement>() : keepUnchanged(root, items);
  const keptIds = new Set<string>();
  for (const item of kept) {
    const messageId = item.dataset.messageId!;
    keptIds.add(messageId);
    const frame = item.querySelector<HTMLIFrameElement>("iframe.body");
    if (frame) frames.set(messageId, frame);
    else frames.delete(messageId);
  }
  for (const messageId of findCounts.keys()) {
    if (!keptIds.has(messageId)) findCounts.delete(messageId);
  }
  replaceItems(root, items);
  for (const [frame, cleanup] of frameCleanups) {
    if (frame.isConnected) continue;
    cleanup();
    frameCleanups.delete(frame);
  }
  // Loading images or switching themes renders again; only a new conversation starts at the top.
  if (opened) window.scrollTo(0, 0);
  post({ type: "ready", threadId: payload.thread.id });
}

/**
 * Swaps into `items` the message cards on the page that would be drawn the same, as when only
 * another message's images arrived. A kept card's frame isn't loaded again. Returns those cards.
 */
function keepUnchanged(root: HTMLElement, items: HTMLElement[]): Set<HTMLElement> {
  const shown = new Map<string, HTMLElement>();
  for (const child of root.children) {
    if (child instanceof HTMLElement && child.dataset.messageId) {
      shown.set(child.dataset.messageId, child);
    }
  }
  const order = new Map([...root.children].map((child, index) => [child, index]));
  const kept = new Set<HTMLElement>();
  // Only cards that keep their order among the kept ones stay: `replaceItems` would have to move
  // any other, and WebKit would load its frame again.
  let last = -1;
  items.forEach((item, index) => {
    const previous = item.dataset.messageId ? shown.get(item.dataset.messageId) : undefined;
    const key = renderKeys.get(item);
    if (!previous || key === undefined || renderKeys.get(previous) !== key) return;
    const position = order.get(previous)!;
    if (position < last) return;
    last = position;
    items[index] = previous;
    kept.add(previous);
  });
  return kept;
}

/**
 * Puts `items` on the page without taking out any that are already there, since WebKit loads a
 * frame again when it leaves the page, even if it comes straight back.
 */
function replaceItems(root: HTMLElement, items: readonly HTMLElement[]): void {
  const keep = new Set(items);
  // `children` is live, so this takes a copy before removing any.
  for (const child of Array.from(root.children)) {
    if (!keep.has(child as HTMLElement)) child.remove();
  }
  let cursor = root.firstElementChild;
  for (const item of items) {
    if (item === cursor) cursor = cursor.nextElementSibling;
    else root.insertBefore(item, cursor);
  }
}

/** Highlights find's matches in a loaded message, and counts them. */
function highlightFrame(messageId: string, frame: HTMLIFrameElement): void {
  const frameDocument = frame.contentDocument;
  if (!frameDocument?.getElementById("email-root")) return;
  findCounts.set(messageId, highlightEmailMatches(frameDocument, findQuery).length);
}

/** Marks the current match, scrolls to it, and tells the shell where find stands. */
/** The matches in every loaded message. */
function findTotal(): number {
  return [...findCounts.values()].reduce((sum, count) => sum + count, 0);
}

function updateFind(): void {
  const messages = current?.thread.messages ?? [];
  const total = findTotal();
  if (activeFind >= total) activeFind = 0;
  let offset = 0;
  for (const message of messages) {
    const frame = frames.get(message.id);
    const marks = frame?.contentDocument?.querySelectorAll<HTMLElement>(
      `mark[${FIND_MATCH_ATTRIBUTE}]`,
    );
    for (const mark of marks ?? []) {
      const active =
        total > 0 && offset + Number(mark.getAttribute(FIND_MATCH_ATTRIBUTE)) === activeFind;
      mark.classList.toggle("active", active);
      if (active && frame) scrollToMatch(frame, mark);
    }
    offset += findCounts.get(message.id) ?? 0;
  }
  post({ type: "find", total, active: activeFind });
}

/** Scrolls the page so the match is in the middle, unless it is already in view. */
function scrollToMatch(frame: HTMLIFrameElement, match: HTMLElement): void {
  const rect = match.getBoundingClientRect();
  const top = frame.getBoundingClientRect().top + rect.top;
  const height = rect.height;
  if (top >= 0 && top + height <= window.innerHeight) return;
  const target = window.scrollY + top - Math.max(0, (window.innerHeight - height) / 2);
  window.scrollTo({ top: Math.max(0, target), behavior: "smooth" });
}

function find(query: string): void {
  if (!current) return;
  const changesLayout = Boolean(query) !== Boolean(findQuery);
  // A match the reader stepped to stays readable once find closes.
  if (!query) openQuoteOfActiveMatch();
  findQuery = query;
  activeFind = 0;
  findCounts.clear();
  if (changesLayout) {
    render(current);
    if (!query) post({ type: "find", total: 0, active: 0 });
    return;
  }
  for (const [messageId, frame] of frames) highlightFrame(messageId, frame);
  updateFind();
}

function openQuoteOfActiveMatch(): void {
  for (const [messageId, frame] of frames) {
    const active = frame.contentDocument?.querySelector(`mark[${FIND_MATCH_ATTRIBUTE}].active`);
    if (active?.closest(`[${QUOTED_HISTORY_ATTRIBUTE}]`)) openQuotes.add(messageId);
  }
}

function findStep(direction: 1 | -1): void {
  const total = findTotal();
  if (!findQuery || !total) return;
  activeFind = (activeFind + direction + total) % total;
  updateFind();
}

window.addEventListener("error", (event) =>
  post({ type: "error", message: String(event.message) }),
);

// Keys pressed outside a message, such as on its header, go to the shell too.
document.addEventListener("keydown", forwardKey);
document.addEventListener("contextmenu", limitContextMenu);
attachOverlayScrollbar(document.documentElement);

/** Runs a call from the shell, which never sees the page's exceptions, reporting any failure. */
function reported<A extends unknown[]>(run: (...args: A) => void): (...args: A) => void {
  return (...args) => {
    try {
      run(...args);
    } catch (error) {
      post({ type: "error", message: error instanceof Error ? error.message : String(error) });
    }
  };
}

const SVG = "http://www.w3.org/2000/svg";

/** An `x` icon, as the shell's `icons/x.svg` draws it. */
function closeIcon(): SVGSVGElement {
  const icon = document.createElementNS(SVG, "svg");
  icon.setAttribute("viewBox", "0 0 24 24");
  icon.setAttribute("fill", "none");
  icon.setAttribute("stroke", "currentColor");
  icon.setAttribute("stroke-width", "2");
  icon.setAttribute("stroke-linecap", "round");
  icon.setAttribute("stroke-linejoin", "round");
  icon.setAttribute("aria-hidden", "true");
  for (const d of ["M18 6 6 18", "m6 6 12 12"]) {
    const path = document.createElementNS(SVG, "path");
    path.setAttribute("d", d);
    icon.append(path);
  }
  return icon;
}

/** Shows the subject and a chip for each label, which takes the label off when clicked. */
function setHeader(header: ConversationHeader | null): void {
  const title = document.getElementById("conversation-title");
  if (!title) return;
  title.hidden = !header;
  if (!header) {
    title.replaceChildren();
    return;
  }
  const subject = element("h1");
  subject.textContent = header.subject;
  const chips = header.labels.map((label) => {
    const chip = element("button", "label-chip");
    chip.type = "button";
    chip.title = `Remove ${label}`;
    chip.append(label, closeIcon());
    chip.addEventListener("click", () => post({ type: "removeLabel", label }));
    return chip;
  });
  title.replaceChildren(subject, ...chips);
}

window.fluxmailReader = {
  render: reported(render),
  setHeader: reported(setHeader),
  relayed: reported(relayed),
  find: reported(find),
  findStep: reported(findStep),
  openLink: reported((url: string) => post(linkMessage(url))),
  describe() {
    const items = [...(document.getElementById("conversation")?.children ?? [])].map((item) => {
      if (item.classList.contains("folded-messages")) {
        return `folded ${item.querySelector(".folded-messages-count")?.textContent}`;
      }
      const state = item.classList.contains("collapsed") ? "collapsed" : "expanded";
      const quote = item.querySelector(".quoted-history:not([hidden])") ? " (quote hidden)" : "";
      return `${state} ${item.querySelector(".from strong")?.textContent ?? ""}${quote}`;
    });
    post({ type: "log", text: items.join(" | ") });
  },
  setDarkMode(dark) {
    if (current && current.darkMode !== dark) render({ ...current, darkMode: dark });
    else applyTheme(dark);
  },
};
