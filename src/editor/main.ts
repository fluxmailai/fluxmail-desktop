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
import { composerBody } from "../renderer/email/composer-body";
import { editorHtmlFromEmail, emailHtmlFromEditor } from "../renderer/email/editor-html";
import { quotedReplyTarget } from "../renderer/email/quoted-reply";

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
  mutedFaint: string;
  accent: string;
}

declare global {
  interface Window {
    fluxmailEditor: {
      setContent(html: string, focus: boolean): void;
      /** The hint shown while the message is empty, such as "Write a reply". */
      setPlaceholder(text: string): void;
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
let lastState = "";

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
  if (event.target instanceof Element && event.target.closest(".tiptap")) return;
  event.preventDefault();
  editor.commands.focus("end");
});

window.fluxmailEditor = {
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
    style.setProperty("--muted-faint", theme.mutedFaint);
    style.setProperty("--accent", theme.accent);
  },
};

showPlaceholder();
postState();
