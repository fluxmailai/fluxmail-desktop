//! A `WKWebView` in a GPUI window, for the reading pane and the compose editor. The page is an
//! HTML string with a policy that allows no script loads, and its script is injected as a user
//! script. Every navigation but the page's own `about:` documents is refused.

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

#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {}

/// Installs the scripts each page load runs: `start_script`, if any, before the page draws, then
/// `page_script` and the script that posts `{"type":"loaded"}` once it has loaded.
///
/// # Safety
///
/// `controller` must be a live WKUserContentController, used on the main thread.
unsafe fn add_user_scripts(controller: &AnyObject, start_script: Option<&str>, page_script: &str) {
    const AT_DOCUMENT_START: isize = 0;
    const AT_DOCUMENT_END: isize = 1;
    let add = |source: &str, injection_time: isize| {
        // SAFETY: WKUserScript comes from the linked WebKit framework, and the caller vouches
        // for `controller`.
        unsafe {
            let script: Allocated<AnyObject> = msg_send![class!(WKUserScript), alloc];
            let script: Retained<AnyObject> = msg_send![
                script,
                initWithSource: &*ns_string(source),
                injectionTime: injection_time,
                forMainFrameOnly: true
            ];
            let _: () = msg_send![controller, addUserScript: &*script];
        }
    };
    if let Some(start_script) = start_script {
        add(start_script, AT_DOCUMENT_START);
    }
    add(page_script, AT_DOCUMENT_END);
    add(
        "window.webkit.messageHandlers.fluxmail.postMessage(JSON.stringify({type: 'loaded'}));",
        AT_DOCUMENT_END,
    );
}

/// What a web view reports.
pub enum WebEvent {
    /// A message the page posted, as a JSON string.
    Message(String),
    /// WebKit's content process ended, from a crash or memory pressure. The page is reloading,
    /// and posts `{"type":"loaded"}` again when it is back.
    Ended,
    /// The user clicked a link, which the view doesn't follow. WebKit doesn't run the page's
    /// listeners in a message frame, which has no scripts, so the click arrives as a navigation.
    Link(String),
}

pub struct WebView {
    pub view: NativeView,
    web_view: Retained<AnyObject>,
    _navigation_delegate: Retained<AnyObject>,
    /// The script injected once each page has loaded, kept to install again with a new start
    /// script.
    page_script: String,
    loaded: bool,
    queued: Vec<String>,
    /// Counts the pages loaded. A reloaded page numbers its requests from 1 again, so an answer
    /// meant for an earlier page must not reach it.
    page: u64,
}

/// The name the page posts its messages to, as `window.webkit.messageHandlers.fluxmail`.
const HANDLER: &str = "fluxmail";

impl Drop for WebView {
    /// Lets go of the message handler, which the content controller would otherwise keep, along
    /// with the sender it owns, after the web view is gone.
    fn drop(&mut self) {
        // SAFETY: `web_view` is the live WKWebView this owns, on the main thread.
        unsafe {
            let configuration: Retained<AnyObject> = msg_send![&*self.web_view, configuration];
            let controller: Retained<AnyObject> = msg_send![&*configuration, userContentController];
            let _: () = msg_send![
                &*controller,
                removeScriptMessageHandlerForName: &*ns_string(HANDLER)
            ];
        }
    }
}

impl WebView {
    /// Creates a web view that shows `shell`, a page whose policy allows no script loads, with
    /// `page_script` injected once it has loaded. The page posts messages as JSON strings to
    /// `window.webkit.messageHandlers.fluxmail`, and a script that posts `{"type":"loaded"}`
    /// runs after `page_script`. `start_script`, if any, runs before the page draws anything,
    /// for what must be right in its first frame, such as its colors.
    pub fn new(
        shell: &'static str,
        page_script: &str,
        start_script: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(Self, mpsc::UnboundedReceiver<WebEvent>)> {
        let (sender, receiver) = mpsc::unbounded();
        // SAFETY: WKWebView and its configuration objects come from the linked WebKit framework,
        // and windows are created on the main thread.
        let (web_view, navigation_delegate) = unsafe {
            let configuration: Allocated<AnyObject> =
                msg_send![class!(WKWebViewConfiguration), alloc];
            let configuration: Retained<AnyObject> = msg_send![configuration, init];
            let content_controller: Retained<AnyObject> =
                msg_send![&*configuration, userContentController];
            add_user_scripts(&content_controller, start_script, page_script);
            let _: () = msg_send![
                &*content_controller,
                addScriptMessageHandler: &*message_handler(sender.clone()),
                name: &*ns_string(HANDLER)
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
            // A force click on a link would otherwise load the page in WebKit's preview, which
            // the navigation delegate never sees.
            let _: () = msg_send![&*web_view, setAllowsLinkPreview: false];
            let navigation_delegate = navigation_delegate(sender, shell);
            let _: () = msg_send![&*web_view, setNavigationDelegate: &*navigation_delegate];
            let _: *mut AnyObject = msg_send![
                &*web_view,
                loadHTMLString: &*ns_string(shell),
                baseURL: ptr::null::<AnyObject>()
            ];
            (web_view, navigation_delegate)
        };
        // SAFETY: `web_view` is a live NSView that isn't in another view hierarchy.
        let view = unsafe { NativeView::new(NonNull::from(&*web_view).cast(), window, cx) }
            .context("this platform cannot show web content")?;
        Ok((
            Self {
                view,
                web_view,
                _navigation_delegate: navigation_delegate,
                page_script: page_script.to_owned(),
                loaded: false,
                queued: Vec::new(),
                page: 0,
            },
            receiver,
        ))
    }

    /// Replaces the start script that runs before the page draws, for the next time the page
    /// loads, such as after its content process ends. The page showing now keeps its own.
    pub fn set_start_script(&self, start_script: &str) {
        // SAFETY: `web_view` is the live WKWebView this owns, on the main thread.
        unsafe {
            let configuration: Retained<AnyObject> = msg_send![&*self.web_view, configuration];
            let controller: Retained<AnyObject> = msg_send![&*configuration, userContentController];
            let _: () = msg_send![&*controller, removeAllUserScripts];
            add_user_scripts(&controller, Some(start_script), &self.page_script);
        }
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

    pub fn run(&mut self, script: String) {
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
pub(crate) struct CGRect {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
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

/// The ivar where the message handler and the navigation delegate keep the Rust value they own.
pub(crate) const SENDER: &CStr = c"sender";

/// Frees the `T` an object keeps in its `SENDER` ivar, then lets NSObject free the object. A
/// handler or delegate goes away with its view, so each composer's frees its own.
pub(crate) extern "C" fn dealloc<T>(this: *mut AnyObject, _: Sel) {
    // SAFETY: AppKit calls this once, on an object of a class built below, whose ivar holds a
    // `Box<T>` written when it was made, or null.
    unsafe {
        let this = &*this;
        if let Some(ivar) = this.class().instance_variable(SENDER) {
            let value = *ivar.load::<*mut c_void>(this);
            if !value.is_null() {
                drop(Box::from_raw(value.cast::<T>()));
            }
        }
        let _: () = msg_send![super(this, class!(NSObject)), dealloc];
    }
}

/// Creates the object the page posts its messages to, as JSON strings.
fn message_handler(sender: mpsc::UnboundedSender<WebEvent>) -> Retained<AnyObject> {
    extern "C" fn received(this: &AnyObject, _: Sel, _: *mut AnyObject, message: *mut AnyObject) {
        let Some(ivar) = this.class().instance_variable(SENDER) else {
            return;
        };
        // SAFETY: The ivar holds the sender leaked below, and WebKit passes a live
        // `WKScriptMessage`. The body is checked to be a string before it is read.
        unsafe {
            // Only the page's own script may post. Mail is shown in frames, which can't run
            // script today, but a message from one must never open links or archive mail.
            let frame: *mut AnyObject = msg_send![message, frameInfo];
            if frame.is_null() || !msg_send![frame, isMainFrame] {
                log::warn!("ignored a page message that didn't come from its main frame");
                return;
            }
            let sender = *ivar.load::<*mut c_void>(this);
            let sender = &*sender.cast::<mpsc::UnboundedSender<WebEvent>>();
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
            let text = CStr::from_ptr(text).to_string_lossy().into_owned();
            sender.unbounded_send(WebEvent::Message(text)).ok();
        }
    }

    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"FluxmailWebMessageHandler", class!(NSObject))
            .expect("the class is only registered here");
        builder.add_ivar::<*mut c_void>(SENDER);
        // SAFETY: The function matches `-userContentController:didReceiveScriptMessage:`.
        unsafe {
            builder.add_method(
                sel!(userContentController:didReceiveScriptMessage:),
                received as extern "C" fn(_, _, _, _),
            );
            builder.add_method(
                sel!(dealloc),
                dealloc::<mpsc::UnboundedSender<WebEvent>> as extern "C" fn(_, _),
            );
        }
        builder.register()
    });
    // SAFETY: The class was built from NSObject above. The web view's content controller keeps
    // the handler while the web view lives, and its `dealloc` frees the sender.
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

/// What the navigation delegate keeps: where to send [`WebEvent::Ended`], and the page to load
/// again then.
struct DelegateState {
    sender: mpsc::UnboundedSender<WebEvent>,
    shell: &'static str,
}

/// Creates a navigation delegate that allows only `about:` documents: the shell page loaded with
/// no base URL, and `about:srcdoc` frames such as the reader's message bodies. It reports a
/// clicked link as [`WebEvent::Link`] and blocks every other navigation, such as a refresh tag.
///
/// The shell pages' CSP lets message frames start navigations to web and mailto addresses, and
/// their sandbox lets them reach custom protocols, so that clicked links get here. That makes
/// this delegate the only thing that stops a message from loading a remote page: never allow
/// another scheme here. `native/demos/links.txt` checks that a message frame stays put.
fn navigation_delegate(
    sender: mpsc::UnboundedSender<WebEvent>,
    shell: &'static str,
) -> Retained<AnyObject> {
    const ALLOW: isize = 1;
    const CANCEL: isize = 0;

    /// Reloads the page after WebKit's content process ends, which would otherwise leave the
    /// view blank.
    extern "C" fn ended(this: &AnyObject, _: Sel, web_view: *mut AnyObject) {
        log::warn!("a web view's content process ended; reloading it");
        // SAFETY: The ivar holds the state leaked below, and WebKit passes the live web view.
        unsafe {
            let Some(ivar) = this.class().instance_variable(SENDER) else {
                return;
            };
            let state = *ivar.load::<*mut c_void>(this);
            let state = &*state.cast::<DelegateState>();
            state.sender.unbounded_send(WebEvent::Ended).ok();
            if !web_view.is_null() {
                let _: *mut AnyObject = msg_send![
                    web_view,
                    loadHTMLString: &*ns_string(state.shell),
                    baseURL: ptr::null::<AnyObject>()
                ];
            }
        }
    }

    extern "C" fn decide(
        this: &AnyObject,
        _: Sel,
        _: *mut AnyObject,
        action: *mut AnyObject,
        handler: &Block<dyn Fn(isize)>,
    ) {
        /// `WKNavigationTypeLinkActivated`.
        const LINK_ACTIVATED: isize = 0;
        // SAFETY: WebKit passes a live `WKNavigationAction`, whose request and URL are objects
        // or nil. The ivar holds the state leaked below.
        unsafe {
            let request: *mut AnyObject = msg_send![action, request];
            let url: *mut AnyObject = if request.is_null() {
                ptr::null_mut()
            } else {
                msg_send![request, URL]
            };
            let text = |object: *mut AnyObject| -> Option<String> {
                if object.is_null() {
                    return None;
                }
                let text: *const c_char = msg_send![object, UTF8String];
                (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned())
            };
            let (scheme, address) = if url.is_null() {
                (None, None)
            } else {
                (
                    text(msg_send![url, scheme]),
                    text(msg_send![url, absoluteString]),
                )
            };
            if scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("about")) {
                handler.call((ALLOW,));
                return;
            }
            let kind: isize = msg_send![action, navigationType];
            if kind == LINK_ACTIVATED
                && let Some(address) = address
                && let Some(ivar) = this.class().instance_variable(SENDER)
            {
                let state = *ivar.load::<*mut c_void>(this);
                let state = &*state.cast::<DelegateState>();
                state.sender.unbounded_send(WebEvent::Link(address)).ok();
            }
        }
        handler.call((CANCEL,));
    }

    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"FluxmailWebNavigationDelegate", class!(NSObject))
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
            builder.add_method(
                sel!(dealloc),
                dealloc::<DelegateState> as extern "C" fn(_, _),
            );
        }
        builder.register()
    });
    // SAFETY: The class was built from NSObject above. `WebView` keeps the delegate while the
    // web view lives, and its `dealloc` frees the state.
    unsafe {
        let delegate: Allocated<AnyObject> = msg_send![*class, alloc];
        let delegate: Retained<AnyObject> = msg_send![delegate, init];
        if let Some(ivar) = class.instance_variable(SENDER) {
            ivar.load_ptr::<*mut c_void>(&delegate)
                .write(Box::into_raw(Box::new(DelegateState { sender, shell })).cast());
        }
        delegate
    }
}
