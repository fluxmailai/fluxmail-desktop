//! Saves the drafts before the app quits from outside the window: from the Dock icon's menu, at
//! logout or restart, or from an AppleScript `quit`, as the Electron app's `before-quit` handler
//! does. GPUI's app delegate implements only `applicationWillTerminate:`, which comes too late to
//! save anything, so this adds `applicationShouldTerminate:` to it. When a composer, draft or
//! reply is open, it cancels that termination and asks the window to save and quit, which it does
//! after `allow` approves the next one. Otherwise the app quits at once, so logging out isn't
//! held up.

use std::cell::{Cell, RefCell};

use objc2::{
    class, ffi, msg_send,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};

const TERMINATE_CANCEL: usize = 0;
const TERMINATE_NOW: usize = 1;

thread_local! {
    static ALLOWED: Cell<bool> = const { Cell::new(false) };
    static UNSAVED: Cell<bool> = const { Cell::new(false) };
    static SAVE_AND_QUIT: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Calls `save_and_quit` when something asks the app to quit while work is unsaved. It runs on
/// the main thread inside AppKit's termination, so it must only schedule work.
pub fn intercept(save_and_quit: impl Fn() + 'static) {
    SAVE_AND_QUIT.with(|callback| *callback.borrow_mut() = Some(Box::new(save_and_quit)));
    let Some(delegate) = AnyClass::get(c"GPUIApplicationDelegate") else {
        log::warn!("GPUI's app delegate wasn't found, so quitting from the Dock won't save drafts");
        return;
    };
    let should_terminate: unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize =
        should_terminate;
    // SAFETY: The class is GPUI's registered app delegate, which doesn't implement this method.
    // The implementation's signature matches the type encoding: an `NSUInteger` result, `self`,
    // the selector and the sender.
    let added = unsafe {
        ffi::class_addMethod(
            (delegate as *const AnyClass).cast_mut(),
            sel!(applicationShouldTerminate:),
            std::mem::transmute::<
                unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize,
                Imp,
            >(should_terminate),
            c"Q@:@".as_ptr(),
        )
    };
    if !added.as_bool() {
        log::warn!("the app delegate already answers applicationShouldTerminate:");
    }
}

/// Says whether a composer, draft or reply is open, so quitting has to save first.
pub fn set_unsaved(unsaved: bool) {
    UNSAVED.with(|value| value.set(unsaved));
}

/// Lets the next termination through, once the window has saved or has nothing to save.
pub fn allow() {
    ALLOWED.with(|value| value.set(true));
}

/// Asks AppKit to quit, as the Dock icon's Quit does. Call it on the main thread outside a GPUI
/// update, since quitting can end the app before it returns.
pub fn terminate() {
    // SAFETY: Runs on the main thread, where GPUI runs the app.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, terminate: std::ptr::null_mut::<AnyObject>()];
    }
}

unsafe extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    if ALLOWED.with(Cell::get) || !UNSAVED.with(Cell::get) {
        return TERMINATE_NOW;
    }
    log::debug!("the app waits for its drafts before quitting");
    SAVE_AND_QUIT.with(|callback| {
        if let Some(callback) = callback.borrow().as_ref() {
            callback();
        }
    });
    TERMINATE_CANCEL
}
