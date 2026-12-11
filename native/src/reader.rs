//! The reading pane's `WKWebView`. It shows `src/reader/shell.html` with the reader script from
//! `src/reader/main.ts`, and renders a conversation when [`ReaderView::show`] passes one in.
//!
//! Every navigation but the page's own `about:` documents is refused, so a message can't move the
//! page anywhere. Link clicks come back as [`ReaderMessage::Open`] for the shell to check and open.

use std::{
    ffi::{CStr, CString, c_char, c_void},
    ptr::{self, NonNull},
    sync::OnceLock,
};

use anyhow::{Context as _, Result};
use block2::Block;
use futures::channel::mpsc;
use gpui::{App, Keystroke, Modifiers, NativeView, Window};
use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject, ClassBuilder, Sel},
    sel,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {}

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
    /// Asks the shell to sign remote image URLs through the image relay.
    Proxy {
        #[serde(rename = "requestId")]
        request_id: u64,
        urls: Vec<String>,
    },
    Error {
        message: String,
    },
    /// A key pressed while the reading pane has keyboard input, for the window's shortcuts.
    Key(ReaderKey),
    /// The user clicked an attachment to save it.
    Save {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "attachmentId")]
        attachment_id: String,
    },
    /// WebKit's content process ended, from a crash or memory pressure. The page is reloading,
    /// and posts `Loaded` again when it is back. The page never sends this one.
    #[serde(skip)]
    Ended,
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

pub struct ReaderView {
    pub view: NativeView,
    web_view: Retained<AnyObject>,
    _navigation_delegate: Retained<AnyObject>,
    loaded: bool,
    queued: Vec<String>,
    /// Counts the pages loaded. A reloaded page numbers its relay requests from 1 again, so an
    /// answer meant for an earlier page must not reach it.
    page: u64,
}

impl ReaderView {
    pub fn new(
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(Self, mpsc::UnboundedReceiver<ReaderMessage>)> {
        let (sender, receiver) = mpsc::unbounded();
        // SAFETY: WKWebView and its configuration objects come from the linked WebKit framework,
        // and windows are created on the main thread.
        let (web_view, navigation_delegate) = unsafe {
            let configuration: Allocated<AnyObject> =
                msg_send![class!(WKWebViewConfiguration), alloc];
            let configuration: Retained<AnyObject> = msg_send![configuration, init];
            let content_controller: Retained<AnyObject> =
                msg_send![&*configuration, userContentController];
            const AT_DOCUMENT_END: isize = 1;
            let script: Allocated<AnyObject> = msg_send![class!(WKUserScript), alloc];
            let script: Retained<AnyObject> = msg_send![
                script,
                initWithSource: &*ns_string(READER),
                injectionTime: AT_DOCUMENT_END,
                forMainFrameOnly: true
            ];
            let _: () = msg_send![&*content_controller, addUserScript: &*script];
            let loaded: Allocated<AnyObject> = msg_send![class!(WKUserScript), alloc];
            let loaded: Retained<AnyObject> = msg_send![
                loaded,
                initWithSource: &*ns_string(
                    "window.webkit.messageHandlers.fluxmail.postMessage(JSON.stringify({type: 'loaded'}));"
                ),
                injectionTime: AT_DOCUMENT_END,
                forMainFrameOnly: true
            ];
            let _: () = msg_send![&*content_controller, addUserScript: &*loaded];
            let _: () = msg_send![
                &*content_controller,
                addScriptMessageHandler: &*message_handler(sender.clone()),
                name: &*ns_string("fluxmail")
            ];

            let web_view: Allocated<AnyObject> = msg_send![class!(WKWebView), alloc];
            let frame = CGRect::default();
            let web_view: Retained<AnyObject> =
                msg_send![web_view, initWithFrame: frame, configuration: &*configuration];
            let draws_background: Retained<AnyObject> =
                msg_send![class!(NSNumber), numberWithBool: false];
            let _: () = msg_send![
                &*web_view,
                setValue: &*draws_background,
                forKey: &*ns_string("drawsBackground")
            ];
            let navigation_delegate = navigation_delegate(sender);
            let _: () = msg_send![&*web_view, setNavigationDelegate: &*navigation_delegate];
            let _: *mut AnyObject = msg_send![
                &*web_view,
                loadHTMLString: &*ns_string(SHELL),
                baseURL: ptr::null::<AnyObject>()
            ];
            (web_view, navigation_delegate)
        };
        // SAFETY: `web_view` is a live NSView that isn't in another view hierarchy.
        let view = unsafe { NativeView::new(NonNull::from(&*web_view).cast(), window, cx) }
            .context("this platform cannot show the reading pane")?;
        Ok((
            Self {
                view,
                web_view,
                _navigation_delegate: navigation_delegate,
                loaded: false,
                queued: Vec::new(),
                page: 0,
            },
            receiver,
        ))
    }

    /// Holds scripts until the reloaded page posts `Loaded`, after the content process ended.
    pub fn content_process_ended(&mut self) {
        self.loaded = false;
        self.queued.clear();
        self.page += 1;
    }

    /// Runs the scripts sent before the page loaded. Returns false when this is a reload, from a
    /// crash or the web view's Reload menu item, which leaves the page blank.
    pub fn set_loaded(&mut self) -> bool {
        self.loaded = true;
        self.page += 1;
        for script in std::mem::take(&mut self.queued) {
            self.evaluate(&script);
        }
        self.page == 1
    }

    /// The page a relay request came from, for [`Self::relayed`].
    pub fn page(&self) -> u64 {
        self.page
    }

    /// Shows a thread as `src/shared/contracts.ts` describes it, with the `cid:` images loaded so
    /// far: data URLs by content ID, by message ID.
    pub fn show(&mut self, thread: &Value, options: ReaderOptions, inline_images: &InlineImages) {
        let mut payload = serde_json::to_value(options).unwrap_or_default();
        payload["thread"] = thread.clone();
        payload["inlineImages"] = json!(inline_images);
        self.run(format!("window.fluxmailReader.render({payload});"));
    }

    /// Answers a [`ReaderMessage::Proxy`] request from `page`: relay URLs, or `None` to keep
    /// images blocked. An answer for a page that has since reloaded is dropped.
    pub fn relayed(&mut self, page: u64, request_id: u64, relay_urls: Option<&Value>) {
        if page != self.page {
            return;
        }
        let relay_urls = relay_urls.cloned().unwrap_or(Value::Null);
        self.run(format!(
            "window.fluxmailReader.relayed({request_id}, {relay_urls});"
        ));
    }

    /// The window the web view is in, for demo steps that send it AppKit events.
    pub fn ns_window(&self) -> Option<Retained<AnyObject>> {
        // SAFETY: The web view is live, and views are used on the main thread.
        unsafe { msg_send![&*self.web_view, window] }
    }

    /// Ends this web view's WebKit content process with SIGKILL, as a crash would, for a demo
    /// step that checks recovery. Reads the process ID from WebKit's private
    /// `_webProcessIdentifier`, so only demos in development builds call it.
    pub fn kill_content_process(&self) {
        // SAFETY: The web view is live, and views are used on the main thread. The process ID is
        // this web view's own content process.
        unsafe {
            let selector = sel!(_webProcessIdentifier);
            let responds: bool = msg_send![&*self.web_view, respondsToSelector: selector];
            let pid: i32 = if responds {
                msg_send![&*self.web_view, _webProcessIdentifier]
            } else {
                0
            };
            log::info!("demo: ending the web content process {pid}");
            if pid > 0 {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }

    /// Logs the window's first responder, for demo steps that check keyboard input.
    pub fn log_first_responder(&self) {
        // SAFETY: The web view is live, and views are used on the main thread.
        unsafe {
            let window: *mut AnyObject = msg_send![&*self.web_view, window];
            let Some(window) = window.as_ref() else {
                return;
            };
            let responder: *mut AnyObject = msg_send![window, firstResponder];
            if let Some(responder) = responder.as_ref() {
                log::info!(
                    "demo: first responder is {}",
                    responder.class().name().to_string_lossy()
                );
            }
        }
    }

    pub fn set_dark_mode(&mut self, dark_mode: bool) {
        self.run(format!("window.fluxmailReader.setDarkMode({dark_mode});"));
    }

    fn run(&mut self, script: String) {
        if self.loaded {
            self.evaluate(&script);
        } else {
            self.queued.push(script);
        }
    }

    fn evaluate(&self, script: &str) {
        // SAFETY: The web view is live, and views are used on the main thread.
        unsafe {
            let _: () = msg_send![
                &*self.web_view,
                evaluateJavaScript: &*ns_string(script),
                completionHandler: ptr::null::<AnyObject>()
            ];
        }
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

// SAFETY: Matches CoreGraphics' `CGRect`, which is four doubles on 64-bit macOS.
unsafe impl objc2::Encode for CGRect {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
        "CGRect",
        &[
            objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]),
            objc2::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]),
        ],
    );
}

pub(crate) fn ns_string(text: &str) -> Retained<AnyObject> {
    let text = CString::new(text.replace('\0', "")).expect("nul bytes were removed");
    // SAFETY: `text` is a valid, nul-terminated UTF-8 string.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

/// Creates the object the page posts its messages to, as JSON strings.
fn message_handler(sender: mpsc::UnboundedSender<ReaderMessage>) -> Retained<AnyObject> {
    const SENDER: &CStr = c"sender";

    extern "C" fn received(this: &AnyObject, _: Sel, _: *mut AnyObject, message: *mut AnyObject) {
        let Some(ivar) = this.class().instance_variable(SENDER) else {
            return;
        };
        // SAFETY: The ivar holds the sender leaked below, and WebKit passes a live
        // `WKScriptMessage`. The body is checked to be a string before it is read.
        unsafe {
            let sender = *ivar.load::<*mut c_void>(this);
            let sender = &*sender.cast::<mpsc::UnboundedSender<ReaderMessage>>();
            let body: *mut AnyObject = msg_send![message, body];
            if body.is_null() {
                return;
            }
            let is_string: bool = msg_send![body, isKindOfClass: class!(NSString)];
            if !is_string {
                return;
            }
            let text: *const c_char = msg_send![body, UTF8String];
            if text.is_null() {
                return;
            }
            let text = CStr::from_ptr(text).to_string_lossy();
            if let Ok(message) = serde_json::from_str::<ReaderMessage>(&text) {
                sender.unbounded_send(message).ok();
            }
        }
    }

    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"FluxmailReaderMessageHandler", class!(NSObject))
            .expect("the class is only registered here");
        builder.add_ivar::<*mut c_void>(SENDER);
        // SAFETY: The function matches `-userContentController:didReceiveScriptMessage:`.
        unsafe {
            builder.add_method(
                sel!(userContentController:didReceiveScriptMessage:),
                received as extern "C" fn(_, _, _, _),
            );
        }
        builder.register()
    });
    // SAFETY: The class was built from NSObject above. The web view's content controller keeps
    // the handler for as long as the window lives, so the sender is never freed while used.
    unsafe {
        let handler: Allocated<AnyObject> = msg_send![*class, alloc];
        let handler: Retained<AnyObject> = msg_send![handler, init];
        if let Some(ivar) = class.instance_variable(SENDER) {
            ivar.load_ptr::<*mut c_void>(&handler)
                .write(Box::into_raw(Box::new(sender)).cast());
        }
        handler
    }
}

/// Creates a navigation delegate that allows only `about:` documents: the shell page loaded with
/// no base URL, and the `about:srcdoc` frames that hold message bodies.
fn navigation_delegate(sender: mpsc::UnboundedSender<ReaderMessage>) -> Retained<AnyObject> {
    const ALLOW: isize = 1;
    const CANCEL: isize = 0;
    const SENDER: &CStr = c"sender";

    /// Reloads the reader after WebKit's content process ends, which would otherwise leave the
    /// pane blank for every conversation after it.
    extern "C" fn ended(this: &AnyObject, _: Sel, web_view: *mut AnyObject) {
        log::warn!("the reading pane's web content process ended; reloading it");
        // SAFETY: The ivar holds the sender leaked below, and WebKit passes the live web view.
        unsafe {
            if let Some(ivar) = this.class().instance_variable(SENDER) {
                let sender = *ivar.load::<*mut c_void>(this);
                let sender = &*sender.cast::<mpsc::UnboundedSender<ReaderMessage>>();
                sender.unbounded_send(ReaderMessage::Ended).ok();
            }
            if !web_view.is_null() {
                let _: *mut AnyObject = msg_send![
                    web_view,
                    loadHTMLString: &*ns_string(SHELL),
                    baseURL: ptr::null::<AnyObject>()
                ];
            }
        }
    }

    extern "C" fn decide(
        _: &AnyObject,
        _: Sel,
        _: *mut AnyObject,
        action: *mut AnyObject,
        handler: &Block<dyn Fn(isize)>,
    ) {
        // SAFETY: WebKit passes a live `WKNavigationAction`, whose request and URL are objects
        // or nil.
        let allowed = unsafe {
            let request: *mut AnyObject = msg_send![action, request];
            let url: *mut AnyObject = if request.is_null() {
                ptr::null_mut()
            } else {
                msg_send![request, URL]
            };
            let scheme: *mut AnyObject = if url.is_null() {
                ptr::null_mut()
            } else {
                msg_send![url, scheme]
            };
            if scheme.is_null() {
                false
            } else {
                let text: *const c_char = msg_send![scheme, UTF8String];
                !text.is_null()
                    && CStr::from_ptr(text)
                        .to_bytes()
                        .eq_ignore_ascii_case(b"about")
            }
        };
        handler.call((if allowed { ALLOW } else { CANCEL },));
    }

    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"FluxmailReaderNavigationDelegate", class!(NSObject))
            .expect("the class is only registered here");
        builder.add_ivar::<*mut c_void>(SENDER);
        // SAFETY: The function matches
        // `-webView:decidePolicyForNavigationAction:decisionHandler:`.
        unsafe {
            builder.add_method(
                sel!(webView:decidePolicyForNavigationAction:decisionHandler:),
                decide as extern "C" fn(_, _, _, _, _),
            );
            // SAFETY: The function matches `-webViewWebContentProcessDidTerminate:`.
            builder.add_method(
                sel!(webViewWebContentProcessDidTerminate:),
                ended as extern "C" fn(_, _, _),
            );
        }
        builder.register()
    });
    // SAFETY: The class was built from NSObject above. The reader keeps the delegate for as long
    // as the window lives, so the sender is never freed while used.
    unsafe {
        let delegate: Allocated<AnyObject> = msg_send![*class, alloc];
        let delegate: Retained<AnyObject> = msg_send![delegate, init];
        if let Some(ivar) = class.instance_variable(SENDER) {
            ivar.load_ptr::<*mut c_void>(&delegate)
                .write(Box::into_raw(Box::new(sender)).cast());
        }
        delegate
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
