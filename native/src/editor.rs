//! The compose editor's `WKWebView`. It shows `src/editor/shell.html` with the Electron composer's
//! TipTap editor from `src/editor/main.ts`. The shell sets the text and runs formatting commands,
//! and the page reports the text, the formatting at the caret and the keys that send or close.

use std::ops::{Deref, DerefMut};

use anyhow::Result;
use futures::{StreamExt as _, future, stream::LocalBoxStream};
use gpui::{App, Rgba, Window};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    theme::Theme,
    web_view::{WebEvent, WebView},
};

const SHELL: &str = include_str!("../../src/editor/shell.html");
const EDITOR: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../.vite/editor/editor.js"
));

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum EditorMessage {
    Loaded,
    /// The text after a change the user made. `html` is what the message sends.
    Change {
        html: String,
        text: String,
    },
    /// The text the shell set, as the editor reads it back.
    Content {
        html: String,
        text: String,
    },
    State(EditorState),
    Key {
        key: EditorKey,
    },
    Focus,
    /// A link in the quoted message.
    Open {
        url: String,
    },
    /// A mailto link in the quoted message, which opens the composer.
    Mailto(crate::model::MailtoFields),
    /// What `openDraft` worked out, once the draft's own text is in the editor.
    Draft(Box<OpenedDraft>),
    /// A line for the log, for demos.
    Log {
        text: String,
    },
    /// Asks the shell to sign the quoted message's remote image URLs through the image relay.
    Proxy {
        #[serde(rename = "requestId")]
        request_id: u64,
        urls: Vec<String>,
    },
    /// WebKit's content process ended. The page is reloading, and posts `Loaded` again.
    #[serde(skip)]
    Ended,
    /// A link the user clicked in the quoted message. The page turns it into `Open` or `Mailto`.
    #[serde(skip)]
    Link {
        url: String,
    },
}

/// The formatting at the caret, for the toolbar.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditorState {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub bullet_list: bool,
    pub ordered_list: bool,
    pub link: bool,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// A saved draft as the composer edits it: the quote the sidecar adds again on sending is out
/// of its text, and a reply's To field names who the reply goes to when the draft names nobody.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedDraft {
    pub html: String,
    pub text: String,
    pub reply_to_message_id: Option<String>,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    /// Attachment tokens, without inline images only the removed quote showed.
    pub attachments: Vec<Value>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EditorKey {
    Send,
    Escape,
}

/// The image settings that decide whether the quoted message's remote images load, as the
/// reader's options do. The fields match the page's `ImagePolicy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagePolicy {
    pub block_remote_images: bool,
    pub image_relay: bool,
    pub image_relay_available: bool,
}

/// Before the settings arrive, remote images stay blocked.
impl Default for ImagePolicy {
    fn default() -> Self {
        Self {
            block_remote_images: true,
            image_relay: true,
            image_relay_available: false,
        }
    }
}

pub struct EditorView {
    web: WebView,
    placeholder: Option<String>,
}

impl EditorView {
    /// Creates the editor in `theme`'s colors, saying `placeholder` while it is empty. The shell
    /// page is white until told otherwise, and what the shell sends once the page has loaded
    /// arrives after its first frame, so both also go in before the page draws: without them a
    /// dark composer flashes white, and a reply first says "Write a message".
    pub fn new(
        theme: &Theme,
        placeholder: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(Self, LocalBoxStream<'static, EditorMessage>)> {
        let start = start_script(theme, placeholder);
        let (web, events) = WebView::new(SHELL, EDITOR, Some(&start), window, cx)?;
        let messages = events
            .filter_map(|event| {
                future::ready(match event {
                    WebEvent::Message(text) => serde_json::from_str(&text)
                        .inspect_err(|error| log::warn!("a page message didn't parse: {error}"))
                        .ok(),
                    WebEvent::Ended => Some(EditorMessage::Ended),
                    WebEvent::Link(url) => Some(EditorMessage::Link { url }),
                })
            })
            .boxed_local();
        Ok((
            Self {
                web,
                placeholder: placeholder.map(str::to_owned),
            },
            messages,
        ))
    }

    /// Replaces the text with `html`, an email body as the editor wrote it, and puts the caret at
    /// the end if `focus` is set.
    pub fn set_content(&mut self, html: &str, focus: bool) {
        let html = json!(html);
        self.web.run(format!(
            "window.fluxmailEditor.setContent({html}, {focus});"
        ));
    }

    /// Runs a toolbar command: `bold`, `italic`, `underline`, `bulletList`, `orderedList`,
    /// `unsetLink`, `undo` or `redo`.
    /// Puts a saved draft in the editor. `input` is the page's `openDraft` input: the draft, the
    /// conversation's messages, the account's address, its attachment tokens and its recipient
    /// fields as typed.
    pub fn open_draft(&mut self, input: &Value) {
        self.web
            .run(format!("window.fluxmailEditor.openDraft({input});"));
    }

    /// Shows `message` under the text behind a toggle, as the Electron composer quotes the
    /// message a reply answers.
    pub fn set_quoted(&mut self, message: &Value) {
        self.web
            .run(format!("window.fluxmailEditor.setQuoted({message});"));
    }

    pub fn set_image_policy(&mut self, policy: ImagePolicy) {
        let policy = json!(policy);
        self.web
            .run(format!("window.fluxmailEditor.setImagePolicy({policy});"));
    }

    /// The page load a [`EditorMessage::Proxy`] request came from, for [`Self::relayed`].
    pub fn page(&self) -> u64 {
        self.web.page()
    }

    /// Answers a [`EditorMessage::Proxy`] request from `page`: relay URLs, or `None` to keep
    /// images blocked. An answer for a page that has since reloaded is dropped.
    pub fn relayed(&mut self, page: u64, request_id: u64, relay_urls: Option<&Value>) {
        if page != self.web.page() {
            return;
        }
        let relay_urls = relay_urls.cloned().unwrap_or(Value::Null);
        self.web.run(format!(
            "window.fluxmailEditor.relayed({request_id}, {relay_urls});"
        ));
    }

    /// Asks the page what a clicked link opens: the browser, or the composer for a mailto link.
    pub fn open_link(&mut self, url: &str) {
        let url = json!(url);
        self.web
            .run(format!("window.fluxmailEditor.openLink({url});"));
    }

    pub fn set_placeholder(&mut self, text: &str) {
        let text = json!(text);
        self.web
            .run(format!("window.fluxmailEditor.setPlaceholder({text});"));
    }

    pub fn command(&mut self, command: &str) {
        let command = json!(command);
        self.web
            .run(format!("window.fluxmailEditor.command({command});"));
    }

    pub fn set_link(&mut self, href: &str) {
        let href = json!(href);
        self.web
            .run(format!("window.fluxmailEditor.setLink({href});"));
    }

    pub fn set_theme(&mut self, theme: &Theme) {
        let colors = json!({
            "background": css(theme.paper),
            "ink": css(theme.ink),
            "muted": css(theme.muted),
            "mutedFaint": css(theme.muted_faint),
            "accent": css(theme.accent),
            "hairline": css(theme.hairline),
            "field": css(theme.field),
            "dark": theme.dark,
        });
        self.web
            .run(format!("window.fluxmailEditor.setTheme({colors});"));
        // A page that loads again, after its content process ends, starts in these colors too.
        self.web
            .set_start_script(&start_script(theme, self.placeholder.as_deref()));
    }
}

/// A script that sets the shell page's color variables from `theme` before it draws, and leaves
/// `placeholder` where `src/editor/main.ts` reads it when it starts. The variables are the ones
/// its `setTheme` sets.
fn start_script(theme: &Theme, placeholder: Option<&str>) -> String {
    let colors = json!({
        "--background": css(theme.paper),
        "--ink": css(theme.ink),
        "--muted": css(theme.muted),
        "--muted-faint": css(theme.muted_faint),
        "--accent": css(theme.accent),
        "--hairline": css(theme.hairline),
        "--field": css(theme.field),
    });
    let placeholder = json!(placeholder);
    format!(
        "(() => {{ const style = document.documentElement.style; \
         for (const [name, value] of Object.entries({colors})) style.setProperty(name, value); \
         window.fluxmailStart = {{ placeholder: {placeholder} }}; }})();"
    )
}

fn css(color: Rgba) -> String {
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "rgba({}, {}, {}, {})",
        channel(color.r),
        channel(color.g),
        channel(color.b),
        color.a
    )
}

impl Deref for EditorView {
    type Target = WebView;

    fn deref(&self) -> &WebView {
        &self.web
    }
}

impl DerefMut for EditorView {
    fn deref_mut(&mut self) -> &mut WebView {
        &mut self.web
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_pages_messages() {
        let change: EditorMessage =
            serde_json::from_str(r#"{"type":"change","html":"<p>Hi</p>","text":"Hi"}"#).unwrap();
        assert!(matches!(change, EditorMessage::Change { text, .. } if text == "Hi"));
        let state: EditorMessage = serde_json::from_str(
            r#"{"type":"state","bold":true,"italic":false,"underline":false,"bulletList":true,
            "orderedList":false,"link":false,"canUndo":true,"canRedo":false}"#,
        )
        .unwrap();
        assert!(
            matches!(state, EditorMessage::State(state) if state.bold && state.bullet_list && state.can_undo)
        );
        let draft: EditorMessage = serde_json::from_str(
            r#"{"type":"draft","html":"<p>Hi</p>","text":"Hi","replyToMessageId":"m1",
            "to":"Ana <ana@example.com>","cc":"","bcc":"","attachments":[{"token":"t"}]}"#,
        )
        .unwrap();
        assert!(matches!(
            draft,
            EditorMessage::Draft(draft)
                if draft.reply_to_message_id.as_deref() == Some("m1") && draft.attachments.len() == 1
        ));
        let key: EditorMessage = serde_json::from_str(r#"{"type":"key","key":"send"}"#).unwrap();
        assert!(matches!(
            key,
            EditorMessage::Key {
                key: EditorKey::Send
            }
        ));
    }

    #[test]
    fn colors_the_page_before_it_draws() {
        let script = start_script(&Theme::dark(), Some("Write a reply"));
        assert!(script.contains(r#""--background":"rgba("#));
        assert!(script.contains(r#""--muted-faint":"rgba("#));
        assert!(script.contains("document.documentElement.style"));
        assert!(script.contains(r#"{ placeholder: "Write a reply" }"#));
        assert!(start_script(&Theme::light(), None).contains("{ placeholder: null }"));
    }

    #[test]
    fn writes_colors_for_css() {
        assert_eq!(css(gpui::rgb(0x315ece)), "rgba(49, 94, 206, 1)");
    }
}
