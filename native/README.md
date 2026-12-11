# Fluxmail native shell (GPUI)

This crate is an early macOS shell for Fluxmail built with [GPUI](https://github.com/zed-industries/gpui). The Electron app in `src/` is still the app we ship. The shell covers reading, searching and triaging mail, and writing new messages. It can't reply, forward or set up accounts yet.

## How it fits together

The Rust binary draws the window, the sidebar and the conversation list with GPUI. Mail comes from a Node process, the sidecar in `src/sidecar/`, which runs the same main-process code as the Electron app: the mail runtime, the SQLite cache, preferences and analytics. The two talk over newline-delimited JSON on the sidecar's stdin and stdout. Each request names an IPC channel from `src/shared/`, and the sidecar answers with its result or an `AppError`. It also pushes app events such as `cache-changed` and `new-mail`.

The reading pane is a WKWebView inside the GPUI window. It loads `src/reader/`, which renders each message through `buildEmailDocument`, so the shell sanitizes HTML, blocks remote images and applies dark mode the same way as the Electron renderer. Each message body is a sandboxed iframe with scripts disabled. The web view can only navigate to `about:` pages, and links open in the default browser through the sidecar's `systemOpenExternal` handler. If WebKit's content process crashes, the pane reloads and shows the open conversation again.

## What works

- The window, the mailbox sidebar with unread, draft and scheduled counts, and the account name
- A virtualized conversation list that loads more pages as you scroll
- Search from the field above the list. Enter runs the search, an empty search goes back to the mailbox, and opening a mailbox leaves search. Archive keeps a result in the list, as in the Electron app. The field suggests filters such as `from:`, `is:unread` and `in:sent` for the word at the caret, as the Electron app does. Up and Down pick one, Enter or Tab inserts it, a click inserts one too, and Escape closes the list (`native/demos/suggestions.txt`).
- The reading pane, with inline `cid:` images, remote images that load through the image relay when that setting is on, and attachment buttons that save the file where you pick, as in the Electron app
- Mark read on open, archive, trash, star, mark read or unread, and Mark as spam under More actions, with the Electron app's rules for each mailbox: Restore instead of Archive in Trash, Discard draft in Drafts, Cancel and discard in Scheduled (which deletes only that message's draft), and no Archive in Scheduled. Rows leave the list at once only where they do in the Electron app, archiving the open conversation opens the next one if Settings ask for it, and the list reloads after each action. Actions that can be undone show a toast with Undo, worded as in the Electron app. The reading pane toolbar acts on the open conversation, and the keyboard shortcuts act on the checked ones when there are any.
- Refresh, a 60 second background sync, and reloads when the cache changes
- Light and dark appearance, following the system or the saved preference
- Settings, from the gear at the bottom of the sidebar, `cmd-,` or the Fluxmail menu: the plan and license key, the connected accounts, appearance, the Dock badge setting, opening the next conversation after archiving, the undo send delay, image blocking, the private image relay, analytics, the versions and the About links. Each change saves at once, as in the Electron app. The accounts list is read-only for now.
- The unread count on the Dock icon when the Dock badge setting is on, and a notification in Notification Center for new mail when the window isn't in front or the Mac is idle or locked, with the same text as the Electron app's. Notification Center only takes notifications from an app bundle, so a bare `native/target/debug/fluxmail` logs them instead.
- Checkboxes on the rows and in the list header, as in the Electron app. While conversations are checked, the header counts them and offers Archive (Restore in Trash), Trash (Discard draft or Cancel and discard where those apply), Mark read or Mark unread, and Mark as spam under More actions. `e`, `#` and `u` act on the checked conversations instead of the open one. Opening a mailbox or a search clears the checks (`native/demos/selection.txt`).
- Labels, as in the Electron app: a Labels section at the bottom of the sidebar, closed until you click its title, opens a label's conversations. Apply label in the reading pane toolbar and the selection header adds one, and the open conversation's labels sit under its subject, where clicking one removes it (`native/demos/labels.txt`). The sidebar scrolls when the labels don't fit, and a menu longer than 360 points scrolls too.
- New messages, from the pencil in the sidebar or `c`. The composer opens over the window as the Electron app's does, with To, Cc, Bcc and Subject fields and the Electron app's TipTap editor in a web view, with its formatting toolbar. The draft saves 1.5 seconds after you stop typing. Send, or Command-Enter, checks the recipients and the message with the Electron app's rules and wording, waits for the last save and sends. With an undo delay set in Settings, the message waits out the delay behind a "Message sent." notice whose Undo cancels it and leaves it in Drafts. Escape or the close button saves the draft and closes, and the trash button deletes it. Mail shortcuts are off while the composer is open (`native/demos/compose.txt`, `native/demos/compose-send.txt`, `native/demos/compose-keys.txt`).
- Saved drafts open in the reading pane, under the conversation or filling the pane when the draft is all it has, as in the Electron app. The draft keeps its attachments, its recipient fields as typed and the message it replies to, and the quote that sending adds back stays out of the editor. Drafts are left out of the reader. The draft saves before the pane moves to another conversation, and a failed save keeps the pane on it. Escape doesn't close it, and mail shortcuts work while focus is outside it. Opening a message in Scheduled cancels its schedule so it opens as a draft. The compose demo steps act on this draft when no new message is open (`native/demos/draft.txt`).
- Keyboard shortcuts: `j` and `k` (or the arrow keys), `e`, `#`, `s`, `u`, `z` or `cmd-z`, `/` or `cmd-k` for search, `cmd-r`, `cmd-,` and `cmd-q`. The single-key shortcuts are off while a text field has focus, and Escape leaves the search field. The mail window's shortcuts are off while Settings is open, and Escape closes it. They also work after you click into a message: the reading pane passes them to the window, but keeps arrow keys, Space and Page Up/Down for scrolling, and `cmd-a` and `cmd-c` for selecting and copying text.

Reply and forward, a draft's quoted message under the editor, scheduled sending, choosing the sender and attaching files, account setup and sign-in, deleting from Trash for good, updates and packaging are not ported yet. The development build also needs `node` on your `PATH` or in Homebrew's `bin` folder. If the shell can't start, for example because it can't find `node` or another copy has the profile open, it says why in an alert when opened from Finder and on stderr when started from a terminal.

## Run it

You need Rust 1.100 or later, since GPUI requires it.

```bash
pnpm native:build
```

This builds the sidecar, the reader and the compose editor with Vite, compiles the crate and wraps the binary in `native/target/debug/Fluxmail Native.app`. To try it on fake mail with a throwaway profile and data directory:

```bash
profile="$(mktemp -d)" && FLUXMAIL_DESKTOP_FAKE_MAIL=1 FLUXMAIL_DESKTOP_TEST_DATA_DIR="$profile" FLUXMAIL_DATA_DIR="$profile/.fluxmail" native/target/debug/fluxmail
```

Without `FLUXMAIL_DESKTOP_TEST_DATA_DIR` the shell uses the installed app's profile in `~/Library/Application Support/Fluxmail`, and without `FLUXMAIL_DATA_DIR` it uses `~/.fluxmail`. The shell and the Electron app each refuse to start while the other has the profile open, and the packaged Electron app says why in a dialog. The mail service holds the shell's lock too, so a shell that crashes can't let Electron in while the service is still writing. Release builds ignore `FLUXMAIL_DESKTOP_FAKE_MAIL` and `FLUXMAIL_DESKTOP_TEST_DATA_DIR`, as the packaged Electron app does.

`FLUXMAIL_NODE` picks the Node binary and `FLUXMAIL_NATIVE_ROOT` picks the checkout that holds `.vite/sidecar/sidecar.cjs`. Run `pnpm native:icons` after changing the icon list in `scripts/native-icons.mjs`.

## Record it

`native/scripts/capture.sh` records the shell without taking over your screen. It loads a helper into the app that creates a temporary virtual display, keeps the app's windows on it and stops the app from taking focus. Then it records that display with ffmpeg.

```bash
pnpm native:capture native/demos/inbox.txt .context/verification/gpui/inbox.mp4
```

A demo file lists steps, one per line, that a debug build runs once the inbox loads: `wait <ms>`, `open <row>`, `next`, `previous`, `archive`, `trash`, `star`, `read`, `undo`, `mailbox <name>`, `label <name>`, `search <text>`, `keys <keystrokes>`, `focus-reader`, `press <letters>`, `kill-reader`, `save <n>`, `save-to <n> <path>`, `click <x> <y>`, `settings`, `setting <name> <value>`, `license <key>`, `scroll-settings <points>`, `appearance <light|dark|system>`, `notify <title> | <body>`, `check <row>`, `check-all`, `compose`, `compose-field <to|cc|bcc|subject> <text>`, `compose-body <text>`, `send`, `undo-send`, `close-compose`, `discard-compose` and `quit`. `keys` presses each key through the keymap, as typing does, for example `keys / r e c e i p t enter`. `focus-reader` gives the reading pane keyboard input, as clicking in a message does, and `press` then sends AppKit key events through it. `kill-reader` ends WebKit's content process to check that the pane reloads (`native/demos/reader.txt`). `save` opens the save panel for the open conversation's nth file, and `save-to` writes it to a path without the panel, since a demo can't click in the panel (`native/demos/attachments.txt`). `click` sends an AppKit click to a point in the window, measured in points from its top left corner, so it goes through the same hit testing as a real click. `keys` and `click` draw a frame after each key or click, because a hidden window can go a long time between frames and GPUI hit-tests clicks against the last one. `setting` changes a setting as its control would, for example `setting undo-send 20` or `setting dock-badge false`, and `license` types a key into the license field and presses Enter (`native/demos/settings.txt`). `notify` handles new mail as a notification from the mail service would, which fake mail never sends. `compose-body` types into the composer's message through the page, because a hidden window never makes the editor's web view first responder, so `press` can't reach it. See `native/src/demo.rs`. `FLUXMAIL_CAPTURE_PREFERENCES` names a `desktop-preferences.json` to start with, such as one with `"appearance":"dark"`. Every capture uses fake mail and a new profile, and it fails if the demo hasn't quit after 180 seconds (`FLUXMAIL_CAPTURE_LIMIT`). It won't start while the screen is locked, since a locked screen records as the bare desktop and macOS won't add a display to it.

The helper uses `CGVirtualDisplay`, a private macOS API. It is only for recordings and is never part of a build of the app.
