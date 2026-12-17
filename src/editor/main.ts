/**
 * The GPUI shell's compose editor: the Electron composer's TipTap editor, in a WKWebView. The
 * shell loads `shell.html`, injects this script, and drives the editor through
 * `window.fluxmailEditor`. The page posts what changes back to the shell as JSON strings. Saving,
 * sending and the fields around the editor stay in the shell.
 */
import { Editor } from "@tiptap/core";
import Link from "@tiptap/extension-link";
import Underline from "@tiptap/extension-underline";
import StarterKit from "@tiptap/starter-kit";
import type { ComposeAttachment, DraftRecipientFields, MailMessage } from "../shared/contracts";
import { formatAddresses, replyRecipient } from "../shared/addresses";
import {
  applyContentScaling,
  buildEmailDocument,
  hasRemoteImages,
  textToHtml,
} from "../renderer/components/EmailHtml";
import { composerBody } from "../renderer/email/composer-body";
import { editorHtmlFromEmail, emailHtmlFromEditor } from "../renderer/email/editor-html";
import { linkMessage, type LinkMessage } from "../renderer/email/link-message";
import { isReplySubject, quotedReplyTarget } from "../renderer/email/quoted-reply";
import { collectRemoteImageUrls } from "../renderer/email/remote-images";
import { attachOverlayScrollbar } from "../renderer/web-view-scrollbar";
import { quotedReplyCitation } from "../shared/quoted-reply";

type Command =
  | "bold"
  | "italic"
  | "underline"
  | "bulletList"
  | "orderedList"
  | "unsetLink"
  | "undo"
  | "redo";

interface EditorState {
  bold: boolean;
  italic: boolean;
  underline: boolean;
  bulletList: boolean;
  orderedList: boolean;
  link: boolean;
  canUndo: boolean;
  canRedo: boolean;
}

type ShellMessage =
  /** The text after a change the user made. `html` is what a message sends. */
  | { type: "change"; html: string; text: string }
  /** The text the shell set with `setContent`, as the editor reads it back. */
  | { type: "content"; html: string; text: string }
  | ({ type: "state" } & EditorState)
  /** A link in the quoted message, which the shell opens in the browser or its composer. */
  | LinkMessage
  /** Command-Enter sends, and Escape closes the composer. */
  | { type: "key"; key: "send" | "escape" }
  | { type: "focus" }
  /** What `openDraft` worked out, after it put the draft's own text in the editor. */
  | {
      type: "draft";
      html: string;
      text: string;
      replyToMessageId?: string;
      to: string;
      cc: string;
      bcc: string;
      attachments: ComposeAttachment[];
    }
  /** Remote image URLs in the quoted message for the shell to sign through the image relay. */
  | { type: "proxy"; requestId: number; urls: string[] }
  /** A line for the shell's log, for demos. */
  | { type: "log"; text: string };

/** The image settings, as the reader gets them. */
interface ImagePolicy {
  blockRemoteImages: boolean;
  /** The saved "load images through the relay" preference. */
  imageRelay: boolean;
  /** Whether the license includes the relay. */
  imageRelayAvailable: boolean;
}

/** The quoted message's remote images, as in the Electron composer's `EmailHtml`. */
type RemoteImages =
  | { status: "blocked" }
  | { status: "loading"; requestId: number }
  | { status: "loaded"; relayUrls?: Record<string, string> };

interface Theme {
  background: string;
  ink: string;
  muted: string;
  mutedFaint: string;
  accent: string;
  hairline: string;
  field: string;
  dark: boolean;
}

declare global {
  interface Window {
    fluxmailEditor: {
      setContent(html: string, focus: boolean): void;
      /** The hint shown while the message is empty, such as "Write a reply". */
      setPlaceholder(text: string): void;
      /** A link the user clicked in the quoted message, which the shell's web view reports. */
      openLink(url: string): void;
      /** The message a reply answers, shown under the text behind a toggle. */
      setQuoted(message: MailMessage | null): void;
      /** The image settings, which decide whether the quoted message's remote images load. */
      setImagePolicy(policy: ImagePolicy): void;
      /** Answers a `proxy` message: relay URLs, or `null` to keep the images blocked. */
      relayed(requestId: number, relayUrls: Record<string, string> | null): void;
      /** Logs the quoted message's state and its images' addresses, for demos. */
      describeQuoted(): void;
      openDraft(input: {
        draft: MailMessage;
        /** The conversation's other messages, oldest first. */
        messages: MailMessage[];
        accountEmail: string;
        attachments: ComposeAttachment[];
        /** The fields as the user typed them, which Fluxmail keeps beside the draft. */
        recipientFields: DraftRecipientFields | null;
      }): void;
      command(command: Command): void;
      setLink(href: string): void;
      /** Types text at the caret, as the keyboard would. */
      insertText(text: string): void;
      focus(): void;
      setTheme(theme: Theme): void;
    };
    /** What the shell sets before the page draws, so its first frame is right. */
    fluxmailStart?: { placeholder: string | null };
    webkit?: { messageHandlers?: { fluxmail?: { postMessage(message: string): void } } };
  }
}

function post(message: ShellMessage): void {
  window.webkit?.messageHandlers?.fluxmail?.postMessage(JSON.stringify(message));
}

const root = document.getElementById("editor")!;
const placeholder = document.getElementById("placeholder")!;
const quotedBlock = document.getElementById("quoted")!;
const quotedToggle = document.getElementById("quoted-toggle")!;
const quotedContent = document.getElementById("quoted-content")!;
// A reply says what it is from its first frame, before the shell can call `setPlaceholder`.
if (window.fluxmailStart?.placeholder) placeholder.textContent = window.fluxmailStart.placeholder;
let lastState = "";
let quotedMessage: MailMessage | null = null;
// Until the shell sends the settings, remote images stay blocked.
let imagePolicy: ImagePolicy = {
  blockRemoteImages: true,
  imageRelay: true,
  imageRelayAvailable: false,
};
// Whether "Load remote images" was pressed for the quoted message, and what came of it.
let imagesRequested = false;
let quotedImages: RemoteImages | null = null;
let nextRequestId = 1;
let darkMode = false;

const editor = new Editor({
  element: root,
  // The Electron composer's extensions and settings, from MailEditor.tsx.
  extensions: [
    StarterKit,
    Underline,
    Link.configure({
      openOnClick: false,
      autolink: true,
      defaultProtocol: "https",
      protocols: ["https", "mailto"],
    }),
  ],
  content: "<p></p>",
  editorProps: {
    attributes: { spellcheck: "true", autocapitalize: "sentences" },
    handleKeyDown: (_view, event) => {
      if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        post({ type: "key", key: "send" });
        return true;
      }
      if (event.key === "Escape") {
        post({ type: "key", key: "escape" });
        return true;
      }
      return false;
    },
  },
  onUpdate() {
    showPlaceholder();
    post({ type: "change", ...content() });
  },
  onTransaction() {
    postState();
  },
  onFocus() {
    post({ type: "focus" });
  },
});

function content(): { html: string; text: string } {
  return {
    html: emailHtmlFromEditor(editor.getHTML()),
    text: editor.getText({ blockSeparator: "\n" }),
  };
}

/** Shows "Write a message" in an empty editor, but not in an empty list, as the Electron app does. */
function showPlaceholder(): void {
  const empty = !editor.getText().trim();
  const emptyList = empty && (editor.isActive("bulletList") || editor.isActive("orderedList"));
  placeholder.hidden = !empty || emptyList;
}

function postState(): void {
  const state: EditorState = {
    bold: editor.isActive("bold"),
    italic: editor.isActive("italic"),
    underline: editor.isActive("underline"),
    bulletList: editor.isActive("bulletList"),
    orderedList: editor.isActive("orderedList"),
    link: editor.isActive("link"),
    canUndo: editor.can().undo(),
    canRedo: editor.can().redo(),
  };
  const serialized = JSON.stringify(state);
  if (serialized === lastState) return;
  lastState = serialized;
  post({ type: "state", ...state });
  showPlaceholder();
}

// A click below the text, in the empty part of the page, puts the caret at the end, as the
// Electron composer's padding does.
document.addEventListener("mousedown", (event) => {
  if (event.target instanceof Element && event.target.closest(".tiptap, #quoted")) return;
  event.preventDefault();
  editor.commands.focus("end");
});

quotedToggle.addEventListener("click", () => {
  quotedContent.hidden = !quotedContent.hidden;
  quotedToggle.title = quotedContent.hidden ? "Show quoted message" : "Hide quoted message";
  renderQuoted();
});

/**
 * Decides whether the quoted message's remote images load, and through what, as the reader does.
 * With the relay on, images only load through relay URLs the shell asks the mail service to
 * sign; if the relay is unavailable or signing fails, they stay blocked rather than loading from
 * the sender.
 */
function quotedImageState(rawHtml: string): RemoteImages {
  if (quotedImages) return quotedImages;
  let state: RemoteImages;
  if (imagePolicy.blockRemoteImages && !imagesRequested) state = { status: "blocked" };
  else if (!imagePolicy.imageRelay) state = { status: "loaded" };
  else if (!imagePolicy.imageRelayAvailable) state = { status: "blocked" };
  else {
    const urls = collectRemoteImageUrls(rawHtml);
    if (!urls.length) state = { status: "loaded", relayUrls: {} };
    else {
      const requestId = nextRequestId++;
      state = { status: "loading", requestId };
      post({ type: "proxy", requestId, urls });
    }
  }
  quotedImages = state;
  return state;
}

/**
 * Shows the quoted message as the reader shows a message, sanitized by the Electron app's
 * `buildEmailDocument` in a frame without scripts, with the reader's "Load remote images" button
 * while its remote images are blocked.
 */
function renderQuoted(): void {
  quotedBlock.hidden = !quotedMessage;
  document.body.classList.toggle("quoting", Boolean(quotedMessage));
  const meta = document.getElementById("quoted-meta")!;
  const body = document.getElementById("quoted-body")!;
  body.replaceChildren();
  if (!quotedMessage || quotedContent.hidden) return;
  meta.textContent = quotedReplyCitation(quotedMessage);
  const rawHtml =
    quotedMessage.body?.html ||
    textToHtml(quotedMessage.body?.text || quotedMessage.snippet || "", {
      reply: isReplySubject(quotedMessage.subject),
    });
  const images = quotedImageState(rawHtml);
  const loadImages = images.status === "loaded";
  if (!loadImages && hasRemoteImages(rawHtml)) {
    const unavailable = imagePolicy.imageRelay && !imagePolicy.imageRelayAvailable;
    const banner = document.createElement("button");
    banner.type = "button";
    banner.className = "remote-images";
    banner.textContent = unavailable
      ? "Image relay unavailable"
      : images.status === "loading"
        ? "Loading images…"
        : "Load remote images";
    banner.disabled = unavailable || images.status === "loading";
    banner.addEventListener("click", () => {
      imagesRequested = true;
      quotedImages = null;
      renderQuoted();
    });
    body.append(banner);
  }
  const frame = document.createElement("iframe");
  // Without allow-top-navigation-to-custom-protocols, WebKit drops a click on a mailto link in
  // the sandboxed frame before the web view's navigation delegate can hand it to the shell.
  frame.setAttribute("sandbox", "allow-same-origin allow-top-navigation-to-custom-protocols");
  frame.setAttribute("referrerpolicy", "no-referrer");
  frame.title = quotedMessage.subject || "Quoted message";
  frame.srcdoc = buildEmailDocument(
    rawHtml,
    {},
    loadImages,
    darkMode,
    images.status === "loaded" ? images.relayUrls : undefined,
  );
  frame.addEventListener("load", () => {
    const frameDocument = frame.contentDocument;
    if (!frameDocument) return;
    const resize = () => {
      const scale = applyContentScaling(frameDocument, frame.clientWidth);
      const emailRoot = frameDocument.getElementById("email-root");
      const height = emailRoot
        ? Math.max(emailRoot.scrollHeight, emailRoot.offsetHeight) * scale
        : frameDocument.documentElement.scrollHeight;
      frame.style.height = `${Math.max(40, Math.ceil(height))}px`;
    };
    resize();
    const observer = new ResizeObserver(() => requestAnimationFrame(resize));
    // The email's root too: a sender stylesheet can pin `html` to the frame's height, and then
    // images that arrive later grow the root alone (see `attachFrame` in the reader).
    const emailRoot = frameDocument.getElementById("email-root");
    if (emailRoot) observer.observe(emailRoot);
    observer.observe(frameDocument.documentElement);
    frameDocument.addEventListener("click", (event) => {
      const link = (event.target as Element | null)?.closest("a");
      if (!link) return;
      event.preventDefault();
      const href = link.getAttribute("href");
      if (href) post(linkMessage(href));
    });
  });
  body.append(frame);
}

window.fluxmailEditor = {
  setQuoted(message) {
    if (message?.id !== quotedMessage?.id) {
      imagesRequested = false;
      quotedImages = null;
    }
    quotedMessage = message;
    quotedContent.hidden = true;
    quotedToggle.title = "Show quoted message";
    renderQuoted();
  },
  setImagePolicy(policy) {
    if (JSON.stringify(policy) === JSON.stringify(imagePolicy)) return;
    imagePolicy = policy;
    quotedImages = null;
    renderQuoted();
  },
  relayed(requestId, relayUrls) {
    if (quotedImages?.status !== "loading" || quotedImages.requestId !== requestId) return;
    quotedImages = relayUrls ? { status: "loaded", relayUrls } : { status: "blocked" };
    if (!relayUrls) imagesRequested = false;
    renderQuoted();
  },
  describeQuoted() {
    const banner = quotedContent.querySelector<HTMLButtonElement>(".remote-images");
    const frame = quotedContent.querySelector("iframe");
    const images = [...(frame?.contentDocument?.images ?? [])].map(
      (image) => image.getAttribute("src") ?? "(none)",
    );
    post({
      type: "log",
      text: [
        quotedMessage ? `quoted ${quotedContent.hidden ? "hidden" : "shown"}` : "no quote",
        banner
          ? `button "${banner.textContent}"${banner.disabled ? " disabled" : ""}`
          : "no button",
        `images ${images.join(", ") || "none"}`,
      ].join(" | "),
    });
  },
  openLink(url) {
    post(linkMessage(url));
  },
  setPlaceholder(text) {
    placeholder.textContent = text;
  },
  setContent(html, focus) {
    editor.commands.setContent(editorHtmlFromEmail(html), { emitUpdate: false });
    showPlaceholder();
    post({ type: "content", ...content() });
    if (focus) editor.commands.focus("end");
  },
  openDraft({ draft, messages, accountEmail, attachments, recipientFields }) {
    // As the Electron reading pane does: a draft answers the message it quotes, even once newer
    // replies have arrived, and otherwise the newest message.
    const answerable = [...messages].reverse().filter((message) => !message.flags.draft);
    const quoted = quotedReplyTarget(draft.body, answerable);
    const replyTarget = quoted ?? answerable[0];
    const body = composerBody({
      initialHtml: draft.body?.html,
      initialText: draft.body?.text,
      replyToMessageId: replyTarget?.id,
      quotedMessageId: quoted?.id,
      initialAttachments: attachments,
    });
    editor.commands.setContent(editorHtmlFromEmail(body.html), { emitUpdate: false });
    showPlaceholder();
    // As the Electron composer does, the original shows under a draft that quotes it.
    window.fluxmailEditor.setQuoted(quoted ?? null);
    // A reply saved with no recipients goes to the message it answers, as the Electron
    // composer fills it in.
    const to = recipientFields?.to ?? formatAddresses(draft.to);
    post({
      type: "draft",
      html: emailHtmlFromEditor(editor.getHTML()),
      text: body.text,
      replyToMessageId: replyTarget?.id,
      to: to || (replyTarget ? replyRecipient(accountEmail, replyTarget) : ""),
      cc: recipientFields?.cc ?? formatAddresses(draft.cc),
      bcc: recipientFields?.bcc ?? formatAddresses(draft.bcc),
      attachments: body.attachments,
    });
  },
  command(command) {
    const chain = editor.chain().focus();
    const commands: Record<Command, () => typeof chain> = {
      bold: () => chain.toggleBold(),
      italic: () => chain.toggleItalic(),
      underline: () => chain.toggleUnderline(),
      bulletList: () => chain.toggleBulletList(),
      orderedList: () => chain.toggleOrderedList(),
      unsetLink: () => chain.unsetLink(),
      undo: () => chain.undo(),
      redo: () => chain.redo(),
    };
    commands[command]().run();
  },
  setLink(href) {
    editor.chain().focus().setLink({ href }).run();
  },
  insertText(text) {
    editor.chain().focus().insertContent(text).run();
  },
  focus() {
    editor.commands.focus();
  },
  setTheme(theme) {
    const style = document.documentElement.style;
    style.setProperty("--background", theme.background);
    style.setProperty("--ink", theme.ink);
    style.setProperty("--muted", theme.muted);
    style.setProperty("--muted-faint", theme.mutedFaint);
    style.setProperty("--accent", theme.accent);
    style.setProperty("--hairline", theme.hairline);
    style.setProperty("--field", theme.field);
    if (darkMode !== theme.dark) {
      darkMode = theme.dark;
      renderQuoted();
    }
  },
};

showPlaceholder();
postState();
// The body's overflow passes to the viewport, so the document is what scrolls.
attachOverlayScrollbar(document.documentElement);
attachOverlayScrollbar(quotedContent);
