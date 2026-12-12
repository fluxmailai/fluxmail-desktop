//! Saves the drafts before the app quits from outside the window: from the Dock icon's menu, at
//! logout, restart or shutdown, or from an AppleScript `quit`, as the Electron app's `before-quit`
//! handler does. GPUI's app delegate implements only `applicationWillTerminate:`, which comes too
//! late to save anything, so this adds `applicationShouldTerminate:` to it. When a composer, draft
//! or reply is open, it answers `NSTerminateLater` and asks the window to save. The window then
//! calls `leave`, which lets the termination, and a logout with it, go on, or `stay` when a save
//! fails or the user keeps an unsent reply. With nothing open the app quits at once.

use std::{
    cell::{Cell, RefCell},
    os::{fd::RawFd, unix::process::CommandExt as _},
};

use gpui::App;
use objc2::{
    class, ffi, msg_send,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};

const TERMINATE_NOW: usize = 1;
const TERMINATE_LATER: usize = 2;

thread_local! {
    /// Set once the window has saved, so the termination that follows goes through.
    static ALLOWED: Cell<bool> = const { Cell::new(false) };
    static UNSAVED: Cell<bool> = const { Cell::new(false) };
    /// Set while AppKit waits for `replyToApplicationShouldTerminate:`.
    static WAITING: Cell<bool> = const { Cell::new(false) };
    static SAVE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Calls `save` when something asks the app to quit while work is unsaved. It runs on the main
/// thread inside AppKit's termination, so it must only schedule work, which ends in `leave` or
/// `stay`.
pub fn intercept(save: impl Fn() + 'static) {
    SAVE.with(|callback| *callback.borrow_mut() = Some(Box::new(save)));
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

/// Quits once the window has saved or has nothing to save: lets a termination AppKit is waiting
/// on go ahead, or starts one.
pub fn leave(cx: &mut App) {
    ALLOWED.with(|value| value.set(true));
    if WAITING.with(Cell::get) {
        reply_later(true, cx);
    } else {
        cx.quit();
    }
}

/// Keeps the app open after a failed save or a kept reply, ending any termination AppKit is
/// waiting on, such as a logout.
pub fn stay(cx: &mut App) {
    if WAITING.with(Cell::get) {
        reply_later(false, cx);
    }
}

/// Answers AppKit outside GPUI's update, since terminating runs GPUI's quit handlers.
fn reply_later(quit: bool, cx: &mut App) {
    WAITING.with(|value| value.set(false));
    log::debug!("answering the termination: {quit}");
    cx.spawn(async move |_| {
        // SAFETY: Runs on the main thread, where AppKit waits for this answer.
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, replyToApplicationShouldTerminate: Bool::new(quit)];
        }
    })
    .detach();
}

thread_local! {
    /// The profile lock, which the mail service inherits on purpose and a restarted copy must not.
    static PROFILE_LOCK: Cell<Option<RawFd>> = const { Cell::new(None) };
}

/// Names the profile lock's descriptor, which `restart` closes in the new copy so that copy can
/// take the lock for itself once this one quits.
pub fn keep_out_of_restarts(lock: RawFd) {
    PROFILE_LOCK.with(|value| value.set(Some(lock)));
}

/// Set in a copy of the app that `restart` starts, which waits for this copy to let go of the
/// profile.
pub const RELAUNCHED: &str = "FLUXMAIL_NATIVE_RELAUNCHED";

/// Starts a new copy of the app and quits this one, as Electron's `app.relaunch()` does. The new
/// copy waits for the profile lock, which this one holds until it has quit.
pub fn restart(cx: &mut App) {
    let lock = PROFILE_LOCK.with(Cell::get);
    let started = std::env::current_exe().and_then(|executable| {
        let mut command = std::process::Command::new(executable);
        command
            .args(std::env::args_os().skip(1))
            .env(RELAUNCHED, "1")
            // A demo runs once, in the copy that was asked to run it.
            .env_remove("FLUXMAIL_NATIVE_DEMO")
            .stdin(std::process::Stdio::null())
            .process_group(0);
        if let Some(lock) = lock {
            // SAFETY: close is async-signal-safe, and the descriptor belongs to the new process
            // between fork and exec.
            unsafe {
                command.pre_exec(move || {
                    libc::close(lock);
                    Ok(())
                });
            }
        }
        command.spawn()
    });
    match started {
        Ok(child) => {
            log::info!("restarting as process {}", child.id());
            leave(cx);
        }
        Err(error) => log::warn!("Fluxmail couldn't restart: {error}"),
    }
}

/// Asks AppKit to quit from its run loop, as the Dock icon's Quit does. Asking from GPUI's code
/// would wait for the drafts inside a main-queue block, which stops GPUI from running anything
/// until AppKit has its answer.
pub fn terminate() {
    // SAFETY: Runs on the main thread, where GPUI runs the app.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![
            app,
            performSelector: sel!(terminate:),
            withObject: std::ptr::null_mut::<AnyObject>(),
            afterDelay: 0f64
        ];
    }
}

unsafe extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    if ALLOWED.with(Cell::get) || !UNSAVED.with(Cell::get) {
        return TERMINATE_NOW;
    }
    // A second request while the window saves waits on the same answer.
    if !WAITING.with(|value| value.replace(true)) {
        log::debug!("the app waits for its drafts before quitting");
        SAVE.with(|callback| {
            if let Some(callback) = callback.borrow().as_ref() {
                callback();
            }
        });
    }
    TERMINATE_LATER
}
