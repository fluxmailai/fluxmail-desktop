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
  textToHtml,
} from "../renderer/components/EmailHtml";
import { composerBody } from "../renderer/email/composer-body";
import { editorHtmlFromEmail, emailHtmlFromEditor } from "../renderer/email/editor-html";
import { linkMessage, type LinkMessage } from "../renderer/email/link-message";
import { isReplySubject, quotedReplyTarget } from "../renderer/email/quoted-reply";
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
    };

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
let lastState = "";
let quotedMessage: MailMessage | null = null;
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
 * Shows the quoted message as the reader shows a message, sanitized by the Electron app's
 * `buildEmailDocument` in a frame without scripts. Remote images stay blocked, since the
 * editor page loads only data URLs.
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
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "allow-same-origin");
  frame.setAttribute("referrerpolicy", "no-referrer");
  frame.title = quotedMessage.subject || "Quoted message";
  frame.srcdoc = buildEmailDocument(rawHtml, {}, false, darkMode);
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
    new ResizeObserver(() => requestAnimationFrame(resize)).observe(frameDocument.documentElement);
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
    quotedMessage = message;
    quotedContent.hidden = true;
    quotedToggle.title = "Show quoted message";
    renderQuoted();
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
