//! Scripted runs for recordings. A development build reads steps from the file that
//! `FLUXMAIL_NATIVE_DEMO` names, one per line, and runs them once the first thread list loads.
//! `native/scripts/capture.sh` uses this to drive the app without a mouse or keyboard.
//!
//! Steps: `wait <ms>`, `open <row>`, `next`, `previous`, `archive`, `trash`, `star`, `read`,
//! `undo`, `mailbox <view>`, `search <text>` (types the text and presses Enter; no text leaves
//! search), `keys <keystrokes>` (presses each, such as `keys cmd-k a enter`, through the keymap
//! as typing does), `focus-reader` (gives the reading pane's web view keyboard input, as a click
//! in a message does), `press <letters>` (AppKit key events sent to the window, so they reach the
//! web view when it has keyboard input), `shortcut <letters>` (sends the action of the menu bar
//! item whose shortcut is Command and each letter, without the key's route to the menu),
//! `clipboard <text>` (puts the text on the clipboard), `dump-clipboard` (logs the clipboard's
//! text), `kill-reader` (ends WebKit's content process, as a crash would), `save <n>` (opens the
//! save panel for the open conversation's nth file), `save-to <n> <path>` (saves it there without
//! the panel), `preview <n>` (opens that file in the preview dialog, or saves it if it isn't a PDF or an image), `click <x> <y>` (an AppKit click at that point
//! in the window, in points from its top left corner, or two with `double-click`), `drag <x> <y> <to x> <to y>` (presses
//! there, moves to the second point in steps and lets go), `settings` (opens Settings), `setting
//! <name> <value>` (changes a setting as its control would, such as `setting dock-badge false` or
//! `setting undo-send 20`), `license <key>` (types a key into the license field and presses
//! Enter), `scroll-settings <points>` (scrolls Settings that far from the top), `appearance <light|dark|system>`, `notify <title> | <body>` (handles new mail as a
//! notification from the mail service would), `check <row>` and `check-all` (as the row's or the
//! header's checkbox would) and `quit`. Blank lines and lines starting with `#` are
//! skipped.

use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui::Keystroke;

use crate::{app::Control, model::Mailbox};

#[derive(Clone, Debug)]
pub enum Step {
    Wait(Duration),
    Open(usize),
    Next,
    Previous,
    Archive,
    Trash,
    Star,
    Read,
    Undo,
    Mailbox(Mailbox),
    Label(String),
    Search(String),
    Keys(Vec<Keystroke>),
    FocusReader,
    KillReader,
    Save(usize),
    Preview(usize),
    SaveTo(usize, std::path::PathBuf),
    Press(String),
    /// Sends the action of the menu bar item with each letter's Command shortcut.
    Shortcut(String),
    /// Puts the text on the general pasteboard, so a demo never logs what was there before.
    Clipboard(String),
    /// Logs the text on the general pasteboard.
    DumpClipboard,
    Click(f64, f64),
    DoubleClick(f64, f64),
    /// Moves the pointer to a point in the window without clicking, showing hover styles and
    /// tooltips there.
    Point(f64, f64),
    /// Presses the left button at one point in the window, moves to another in steps and lets go
    /// there, as dragging with the mouse does.
    Drag(f64, f64, f64, f64),
    OpenSettings,
    Setting(Control, serde_json::Value),
    License(String),
    ScrollSettings(f32),
    Appearance(String),
    Notify(String, String),
    Check(usize),
    CheckAll,
    Compose,
    /// Logs the open composer's fields, to check a draft round trip on fake mail.
    DumpCompose,
    /// Logs the open conversation's messages, to check where a reply landed on fake mail.
    DumpThread,
    Reply(crate::app::ReplyKind),
    /// Sets a compose field: `to`, `cc`, `bcc` or `subject`.
    ComposeField(String, String),
    /// Types into the composer's message. The hidden demo window can't make the web view first
    /// responder, so this inserts the text in the page as an input method would.
    ComposeBody(String),
    /// Gives the composer's message keyboard input, as a click in it does.
    FocusEditor,
    Send,
    CloseCompose,
    DiscardCompose,
    /// Chooses the nth address in the open composer's From menu.
    Sender(usize),
    /// Attaches files to the open composer, as if picked in the file panel.
    Attach(Vec<String>),
    /// Undo on the nth delivery notice, oldest first, or on the latest that has one.
    UndoSend(Option<usize>),
    /// Schedules the open composer's message for a local time, as the Send at field would, or
    /// for the field's first time without one.
    ScheduleSend(String),
    /// Logs the delivery notices.
    DumpDeliveries,
    /// Starts adding an account: `gmail` signs in at once, `outlook` and `imap` open the dialog.
    Connect(String),
    /// Reconnects the nth account, as its Settings button does.
    ReconnectAccount(usize),
    /// Removes the nth account, as its Settings button does.
    RemoveAccount(usize),
    /// Types into a field of the account setup dialog.
    SetupField(crate::app::SetupField, String),
    /// Clicks a button or checkbox of the account setup dialog.
    SetupClick(String),
    /// Logs the accounts and the account setup dialog.
    DumpAccounts,
    /// Answers the next prompt with its nth button, as a click in the sheet would.
    Answer(usize),
    /// Clicks the window's close button, which waits for the drafts to save.
    CloseWindow,
    /// Right-clicks the nth row, opening its menu.
    RowMenu(usize),
    /// Puts the pointer over the nth row as far as the list knows, which shows its buttons. A
    /// demo can't move the real pointer.
    Hover(usize),
    /// Logs the open menu's entries.
    DumpMenu,
    /// Presses Check for updates in Settings.
    CheckForUpdates,
    /// Presses Restart to update.
    InstallUpdate,
    /// Asks AppKit to quit, as the Dock icon's Quit, logging out and AppleScript do.
    Terminate,
    /// Presses the error screen's Restart Fluxmail or Try again.
    Restart,
    /// Acts as if the window gained (`true`) or lost (`false`) focus, which a hidden window can't.
    FocusWindow(bool),
    /// Selects the open menu's entry with this label.
    PickMenu(String),
    /// Logs the reader's message cards and count rows.
    DumpReader,
    /// Logs the account the list is filtered to, the sidebar's counts and labels, and the rows.
    DumpList,
    /// Runs a script in the reader page, such as a click on a message header.
    ReaderEval(String),
    /// Runs a script in the composer's editor page, such as a click on the quoted message's toggle.
    ComposeEval(String),
    Quit,
}

/// The steps to run, if this is a development build started with `FLUXMAIL_NATIVE_DEMO`.
pub fn steps_from_env() -> Result<Option<Vec<Step>>> {
    if !cfg!(debug_assertions) {
        return Ok(None);
    }
    let Some(path) = std::env::var_os("FLUXMAIL_NATIVE_DEMO") else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path).context("could not read the demo steps")?;
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(parse)
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

fn parse(line: &str) -> Result<Step> {
    let (name, argument) = line.split_once(' ').unwrap_or((line, ""));
    let argument = argument.trim();
    Ok(match name {
        "wait" => Step::Wait(Duration::from_millis(argument.parse()?)),
        "open" => Step::Open(argument.parse()?),
        "next" => Step::Next,
        "previous" => Step::Previous,
        "archive" => Step::Archive,
        "trash" => Step::Trash,
        "star" => Step::Star,
        "read" => Step::Read,
        "undo" => Step::Undo,
        "mailbox" => Step::Mailbox(
            Mailbox::ALL
                .into_iter()
                .find(|mailbox| mailbox.view() == argument)
                .with_context(|| format!("unknown mailbox {argument}"))?,
        ),
        "label" => Step::Label(argument.to_string()),
        "compose" => Step::Compose,
        "reply" => Step::Reply(crate::app::ReplyKind::Reply),
        "reply-all" => Step::Reply(crate::app::ReplyKind::ReplyAll),
        "forward" => Step::Reply(crate::app::ReplyKind::Forward),
        "compose-field" => {
            let (name, text) = argument.split_once(' ').unwrap_or((argument, ""));
            Step::ComposeField(name.to_string(), text.trim().to_string())
        }
        "compose-body" => Step::ComposeBody(argument.to_string()),
        "focus-editor" => Step::FocusEditor,
        "send" => Step::Send,
        "close-compose" => Step::CloseCompose,
        "discard-compose" => Step::DiscardCompose,
        // Paths are relative to the working directory, as the file panel's are absolute.
        "attach" => {
            let directory = std::env::current_dir()?;
            Step::Attach(
                argument
                    .split_whitespace()
                    .map(|path| directory.join(path).to_string_lossy().into_owned())
                    .collect(),
            )
        }
        "undo-send" if argument.is_empty() => Step::UndoSend(None),
        "undo-send" => Step::UndoSend(Some(argument.parse()?)),
        "dump-deliveries" => Step::DumpDeliveries,
        "connect" => Step::Connect(argument.to_string()),
        "reconnect-account" => Step::ReconnectAccount(argument.parse()?),
        "remove-account" => Step::RemoveAccount(argument.parse()?),
        "setup-field" => {
            let (name, text) = argument.split_once(' ').unwrap_or((argument, ""));
            let field = crate::app::SetupField::from_name(name)
                .with_context(|| format!("unknown setup field {name}"))?;
            Step::SetupField(field, text.to_string())
        }
        "setup-click" => Step::SetupClick(argument.to_string()),
        "dump-accounts" => Step::DumpAccounts,
        "answer" => Step::Answer(argument.parse()?),
        "close-window" => Step::CloseWindow,
        "row-menu" => Step::RowMenu(argument.parse()?),
        "hover" => Step::Hover(argument.parse()?),
        "dump-menu" => Step::DumpMenu,
        "check-for-updates" => Step::CheckForUpdates,
        "install-update" => Step::InstallUpdate,
        "terminate" => Step::Terminate,
        "restart" => Step::Restart,
        "focus-window" => Step::FocusWindow(argument.parse()?),
        "pick-menu" => Step::PickMenu(argument.to_string()),
        "dump-reader" => Step::DumpReader,
        "dump-list" => Step::DumpList,
        "reader-eval" => Step::ReaderEval(argument.to_string()),
        "compose-eval" => Step::ComposeEval(argument.to_string()),
        "sender" => Step::Sender(argument.parse()?),
        "schedule-send" => Step::ScheduleSend(argument.to_string()),
        "search" => Step::Search(argument.to_string()),
        "press" => Step::Press(argument.to_string()),
        "shortcut" => Step::Shortcut(argument.to_string()),
        "clipboard" => Step::Clipboard(argument.to_string()),
        "dump-clipboard" => Step::DumpClipboard,
        "focus-reader" => Step::FocusReader,
        "kill-reader" => Step::KillReader,
        "save" => Step::Save(argument.parse()?),
        "preview" => Step::Preview(argument.parse()?),
        "save-to" => {
            let (index, path) = argument
                .split_once(' ')
                .context("save-to takes a file number and a path")?;
            Step::SaveTo(index.parse()?, path.trim().into())
        }
        "keys" => Step::Keys(
            argument
                .split_whitespace()
                .map(|key| {
                    // `Keystroke::parse` takes a static string. A demo is read once, in development.
                    let key: &'static str = Box::leak(key.to_string().into_boxed_str());
                    Keystroke::parse(key).map_err(|_| anyhow!("unknown key {key}"))
                })
                .collect::<Result<_>>()?,
        ),
        "click" => {
            let (x, y) = argument
                .split_once(' ')
                .context("click takes an x and a y")?;
            Step::Click(x.parse()?, y.trim().parse()?)
        }
        "double-click" => {
            let (x, y) = argument
                .split_once(' ')
                .context("double-click takes an x and a y")?;
            Step::DoubleClick(x.parse()?, y.trim().parse()?)
        }
        "point" => {
            let (x, y) = argument
                .split_once(' ')
                .context("point takes an x and a y")?;
            Step::Point(x.parse()?, y.trim().parse()?)
        }
        "drag" => {
            let points = argument
                .split_whitespace()
                .map(str::parse)
                .collect::<Result<Vec<f64>, _>>()?;
            let [x, y, to_x, to_y] = points[..] else {
                bail!("drag takes a starting x and y and an ending x and y");
            };
            Step::Drag(x, y, to_x, to_y)
        }
        "settings" => Step::OpenSettings,
        "setting" => {
            let (name, value) = argument
                .split_once(' ')
                .context("setting takes a name and a value")?;
            let control =
                Control::from_name(name).with_context(|| format!("unknown setting {name}"))?;
            let value = match value.trim() {
                "true" => serde_json::Value::Bool(true),
                "false" => serde_json::Value::Bool(false),
                value => match value.parse::<u32>() {
                    Ok(number) => number.into(),
                    Err(_) => value.into(),
                },
            };
            Step::Setting(control, value)
        }
        "license" => Step::License(argument.to_string()),
        "scroll-settings" => Step::ScrollSettings(argument.parse()?),
        "appearance" if matches!(argument, "light" | "dark" | "system") => {
            Step::Appearance(argument.to_string())
        }
        "notify" => {
            let (title, body) = argument
                .split_once('|')
                .context("notify takes a title and a body separated by |")?;
            Step::Notify(title.trim().to_string(), body.trim().to_string())
        }
        "check" => Step::Check(argument.parse()?),
        "check-all" => Step::CheckAll,
        "quit" => Step::Quit,
        "dump-compose" => Step::DumpCompose,
        "dump-thread" => Step::DumpThread,
        _ => bail!("unknown demo step: {line}"),
    })
}
