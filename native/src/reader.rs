//! The reading pane's `WKWebView`. It shows `src/reader/shell.html` with the reader script from
//! `src/reader/main.ts`, and renders a conversation when [`ReaderView::show`] passes one in.
//!
//! Every navigation but the page's own `about:` documents is refused, so a message can't move the
//! page anywhere (see [`WebView`]). Link clicks come back as [`ReaderMessage::Open`] for the shell
//! to check and open.

use std::ops::{Deref, DerefMut};

use anyhow::Result;
use futures::{StreamExt as _, future, stream::LocalBoxStream};
use gpui::{App, Keystroke, Modifiers, Window};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::web_view::{WebEvent, WebView};

const SHELL: &str = include_str!("../../src/reader/shell.html");
const READER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../.vite/reader/reader.js"
));

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ReaderMessage {
    Loaded,
    Ready,
    Open {
        url: String,
    },
    /// A mailto link, which opens the composer.
    Mailto(crate::model::MailtoFields),
    /// Asks the shell to sign remote image URLs through the image relay.
    Proxy {
        #[serde(rename = "requestId")]
        request_id: u64,
        urls: Vec<String>,
    },
    Error {
        message: String,
    },
    /// What the page shows, for demos.
    Log {
        text: String,
    },
    /// How many matches find shows, and which of them is current.
    Find {
        total: usize,
        active: usize,
    },
    /// A key pressed while the reading pane has keyboard input, for the window's shortcuts.
    Key(ReaderKey),
    /// The user clicked a label chip to take the label off the conversation.
    RemoveLabel {
        label: String,
    },
    /// The user clicked an attachment to save it.
    Save {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "attachmentId")]
        attachment_id: String,
    },
    /// The user clicked a PDF or image attachment to show it in the preview dialog.
    Preview {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "attachmentId")]
        attachment_id: String,
    },
    /// WebKit's content process ended, from a crash or memory pressure. The page is reloading,
    /// and posts `Loaded` again when it is back. The page never sends this one.
    #[serde(skip)]
    Ended,
    /// A link the user clicked. The page turns it into `Open` or `Mailto`.
    #[serde(skip)]
    Link {
        url: String,
    },
}

/// A key press the reader passes on, with `KeyboardEvent`'s `key` and `code`.
#[derive(Debug, Deserialize)]
pub struct ReaderKey {
    key: String,
    code: String,
    meta: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
}

impl ReaderKey {
    /// The keystroke GPUI would have seen for this press, so the keymap matches it the same way:
    /// `#` by the character typed, `shift-u` by the key and its modifiers.
    pub fn keystroke(&self) -> Option<Keystroke> {
        let modifiers = Modifiers {
            control: self.ctrl,
            alt: self.alt,
            shift: self.shift,
            platform: self.meta,
            function: false,
        };
        let named = match self.key.as_str() {
            "Escape" => Some("escape"),
            "Enter" => Some("enter"),
            "Backspace" => Some("backspace"),
            "Delete" => Some("delete"),
            _ => None,
        };
        if let Some(name) = named {
            return Some(Keystroke {
                modifiers,
                key: name.to_string(),
                key_char: None,
            });
        }
        let mut characters = self.key.chars();
        let (Some(character), None) = (characters.next(), characters.next()) else {
            return None;
        };
        // The key as the layout names it, so `cmd-k` matches on Dvorak and AZERTY too: `u` for
        // `U`. Only a shifted digit row key, such as `#`, takes its digit from the key's position.
        let key = match self.code.strip_prefix("Digit") {
            Some(digit) if self.shift && !character.is_alphanumeric() => digit.to_string(),
            _ => character.to_lowercase().to_string(),
        };
        Some(Keystroke {
            modifiers,
            key,
            key_char: (!self.meta && !self.ctrl).then(|| character.to_string()),
        })
    }
}

/// `cid:` images as data URLs, by content ID, by message ID.
pub type InlineImages =
    std::collections::HashMap<String, std::collections::HashMap<String, String>>;

/// How the reader shows a conversation. The fields match the reader's `RenderPayload`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderOptions {
    pub dark_mode: bool,
    pub block_remote_images: bool,
    pub image_relay: bool,
    pub image_relay_available: bool,
}

/// The subject and label chips above the messages, which scroll with them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReaderHeader {
    pub subject: String,
    pub labels: Vec<String>,
}

pub struct ReaderView {
    web: WebView,
    /// What the page's header shows, so an unchanged one isn't sent again.
    header: Option<Option<ReaderHeader>>,
}

impl ReaderView {
    pub fn new(
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(Self, LocalBoxStream<'static, ReaderMessage>)> {
        let (web, events) = WebView::new(SHELL, READER, None, window, cx)?;
        let messages = events
            .filter_map(|event| {
                future::ready(match event {
                    WebEvent::Message(text) => serde_json::from_str(&text)
                        .inspect_err(|error| log::warn!("a page message didn't parse: {error}"))
                        .ok(),
                    WebEvent::Ended => Some(ReaderMessage::Ended),
                    WebEvent::Link(url) => Some(ReaderMessage::Link { url }),
                })
            })
            .boxed_local();
        Ok((Self { web, header: None }, messages))
    }

    /// Shows a thread as `src/shared/contracts.ts` describes it, with the `cid:` images loaded so
    /// far: data URLs by content ID, by message ID.
    pub fn show(&mut self, thread: &Value, options: ReaderOptions, inline_images: &InlineImages) {
        let mut payload = serde_json::to_value(options).unwrap_or_default();
        payload["thread"] = thread.clone();
        payload["inlineImages"] = json!(inline_images);
        self.web
            .run(format!("window.fluxmailReader.render({payload});"));
    }

    /// Answers a [`ReaderMessage::Proxy`] request from `page`: relay URLs, or `None` to keep
    /// images blocked. An answer for a page that has since reloaded is dropped.
    pub fn relayed(&mut self, page: u64, request_id: u64, relay_urls: Option<&Value>) {
        if page != self.web.page() {
            return;
        }
        let relay_urls = relay_urls.cloned().unwrap_or(Value::Null);
        self.web.run(format!(
            "window.fluxmailReader.relayed({request_id}, {relay_urls});"
        ));
    }

    /// Asks the page what a clicked link opens: the browser, or the composer for a mailto link.
    pub fn open_link(&mut self, url: &str) {
        let url = json!(url);
        self.web
            .run(format!("window.fluxmailReader.openLink({url});"));
    }

    /// Highlights `query` in the conversation, or closes find when it is empty.
    pub fn find(&mut self, query: &str) {
        let query = serde_json::to_string(query).unwrap_or_default();
        self.web
            .run(format!("window.fluxmailReader.find({query});"));
    }

    /// Moves to the next match, or with a negative `direction` the previous one.
    pub fn find_step(&mut self, direction: i32) {
        let direction = direction.signum();
        self.web
            .run(format!("window.fluxmailReader.findStep({direction});"));
    }

    /// Shows `header` above the messages, or none, if the page doesn't show it already.
    pub fn set_header(&mut self, header: Option<ReaderHeader>) {
        if self.header.as_ref() == Some(&header) {
            return;
        }
        let payload = serde_json::to_string(&header).unwrap_or_else(|_| "null".into());
        self.web
            .run(format!("window.fluxmailReader.setHeader({payload});"));
        self.header = Some(header);
    }

    /// Forgets what the page showed, after it reloaded blank.
    pub fn reloaded(&mut self) {
        self.header = None;
    }

    pub fn set_dark_mode(&mut self, dark_mode: bool) {
        self.web
            .run(format!("window.fluxmailReader.setDarkMode({dark_mode});"));
    }
}

impl Deref for ReaderView {
    type Target = WebView;

    fn deref(&self) -> &WebView {
        &self.web
    }
}

impl DerefMut for ReaderView {
    fn deref_mut(&mut self) -> &mut WebView {
        &mut self.web
    }
}

#[cfg(test)]
mod tests {
    use gpui::{KeybindingKeystroke, Keystroke};

    use super::ReaderKey;

    fn press(key: &str, code: &str, shift: bool, meta: bool) -> Keystroke {
        ReaderKey {
            key: key.to_string(),
            code: code.to_string(),
            meta,
            ctrl: false,
            alt: false,
            shift,
        }
        .keystroke()
        .expect("a key the shell can match")
    }

    fn binding(text: &'static str) -> KeybindingKeystroke {
        KeybindingKeystroke::from_keystroke(Keystroke::parse(text).expect("a valid binding"))
    }

    #[test]
    fn forwarded_keys_match_the_window_bindings() {
        let cases = [
            (press("j", "KeyJ", false, false), "j"),
            (press("u", "KeyU", false, false), "u"),
            (press("#", "Digit3", true, false), "#"),
            (press("U", "KeyU", true, false), "shift-u"),
            (press("/", "Slash", false, false), "/"),
            (press("k", "KeyK", false, true), "cmd-k"),
            // Dvorak puts k where QWERTY has v, and AZERTY puts z where QWERTY has w.
            (press("k", "KeyV", false, true), "cmd-k"),
            (press("z", "KeyW", false, true), "cmd-z"),
            (press("U", "KeyF", true, false), "shift-u"),
            (press("z", "KeyZ", false, true), "cmd-z"),
            (press("Escape", "Escape", false, false), "escape"),
        ];
        for (pressed, expected) in cases {
            assert!(
                pressed.should_match(&binding(expected)),
                "{pressed:?} should match {expected}"
            );
        }
        assert!(!press("j", "KeyJ", false, false).should_match(&binding("k")));
        assert!(!press("u", "KeyU", false, false).should_match(&binding("shift-u")));
        assert!(!press("U", "KeyU", true, false).should_match(&binding("u")));
        assert!(!press("p", "KeyR", false, true).should_match(&binding("cmd-r")));
    }
}
