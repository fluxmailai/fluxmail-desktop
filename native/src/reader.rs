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
use gpui::{App, NativeView, Window};
use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject, ClassBuilder, Sel},
    sel,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
}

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
                addScriptMessageHandler: &*message_handler(sender),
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
            let navigation_delegate = navigation_delegate();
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
            },
            receiver,
        ))
    }

    pub fn set_loaded(&mut self) {
        self.loaded = true;
        for script in std::mem::take(&mut self.queued) {
            self.evaluate(&script);
        }
    }

    /// Shows a thread as `src/shared/contracts.ts` describes it.
    pub fn show(&mut self, thread: &Value, options: ReaderOptions) {
        let mut payload = serde_json::to_value(options).unwrap_or_default();
        payload["thread"] = thread.clone();
        self.run(format!("window.fluxmailReader.render({payload});"));
    }

    /// Answers a [`ReaderMessage::Proxy`] request: relay URLs, or `None` to keep images blocked.
    pub fn relayed(&mut self, request_id: u64, relay_urls: Option<&Value>) {
        let relay_urls = relay_urls.cloned().unwrap_or(Value::Null);
        self.run(format!(
            "window.fluxmailReader.relayed({request_id}, {relay_urls});"
        ));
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

fn ns_string(text: &str) -> Retained<AnyObject> {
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
fn navigation_delegate() -> Retained<AnyObject> {
    const ALLOW: isize = 1;
    const CANCEL: isize = 0;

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
        // SAFETY: The function matches
        // `-webView:decidePolicyForNavigationAction:decisionHandler:`.
        unsafe {
            builder.add_method(
                sel!(webView:decidePolicyForNavigationAction:decisionHandler:),
                decide as extern "C" fn(_, _, _, _, _),
            );
        }
        builder.register()
    });
    // SAFETY: The class was built from NSObject above.
    unsafe {
        let delegate: Allocated<AnyObject> = msg_send![*class, alloc];
        msg_send![delegate, init]
    }
}
