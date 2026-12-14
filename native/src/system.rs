//! The Dock badge and new mail notifications, as the Electron main process shows them with
//! `app.dock.setBadge` and `Notification`.

use std::{
    ffi::c_void,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use block2::{Block, RcBlock};
use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};

use crate::web_view::ns_string;

/// `NEW_MAIL_IDLE_SECONDS` in `src/main/new-mail-notifications.ts`: how long without input before
/// a focused window no longer counts as one the user is reading.
const NEW_MAIL_IDLE_SECONDS: f64 = 60.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleState {
    Active,
    Idle,
    Locked,
}

/// `shouldNotifyNewMail` in `src/main/new-mail-notifications.ts`. New mail is already on screen
/// while the user has the window in front, so it only notifies then if the computer is idle or
/// locked.
pub fn should_notify(window_active: bool, idle: IdleState) -> bool {
    !window_active || matches!(idle, IdleState::Idle | IdleState::Locked)
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    fn CGSessionCopyCurrentDictionary() -> *mut AnyObject;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

// Linked so that `UNUserNotificationCenter` is there to look up.
#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

/// Whether the screen is locked, or how long since the last keyboard or mouse input, as
/// Electron's `powerMonitor.getSystemIdleState(60)` reports.
pub fn idle_state() -> IdleState {
    const COMBINED_SESSION_STATE: i32 = 0;
    const ANY_INPUT_EVENT: u32 = u32::MAX;
    // SAFETY: Both calls only read the login session's state. The dictionary comes from a Copy
    // function, so it is released here, and it is toll-free bridged to NSDictionary.
    unsafe {
        let session = CGSessionCopyCurrentDictionary();
        if !session.is_null() {
            let locked: *mut AnyObject =
                msg_send![session, objectForKey: &*ns_string("CGSSessionScreenIsLocked")];
            let locked = !locked.is_null() && {
                let value: Bool = msg_send![locked, boolValue];
                value.as_bool()
            };
            CFRelease(session.cast());
            if locked {
                return IdleState::Locked;
            }
        }
        let idle = CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT_EVENT);
        if idle >= NEW_MAIL_IDLE_SECONDS {
            IdleState::Idle
        } else {
            IdleState::Active
        }
    }
}

/// Shows the unread count on the app's Dock icon, or clears it when `count` is none or zero.
pub fn set_dock_badge(count: Option<u32>) {
    let label = count
        .filter(|count| *count > 0)
        .map(|count| count.to_string())
        .unwrap_or_default();
    // SAFETY: GPUI has started NSApplication on this, the main thread.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let tile: *mut AnyObject = msg_send![app, dockTile];
        let _: () = msg_send![tile, setBadgeLabel: &*ns_string(&label)];
    }
}

/// Whether Reduce Motion is on in System Settings' Accessibility pane, which the Electron app
/// reads as `prefers-reduced-motion`.
pub fn reduce_motion() -> bool {
    // SAFETY: `sharedWorkspace` is always there, and the property only reads a setting.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let reduce: Bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        reduce.as_bool()
    }
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification: *mut AnyObject;
}

/// Calls `changed` on the main thread whenever an Accessibility display option such as Reduce
/// Motion changes, for as long as the app runs.
pub fn observe_reduce_motion(changed: impl Fn() + 'static) {
    let block = RcBlock::new(move |_notification: *mut AnyObject| changed());
    // SAFETY: Called on the main thread. The notification center copies the block and keeps the
    // observer until it is removed, which it never is.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let center: *mut AnyObject = msg_send![workspace, notificationCenter];
        let queue: *mut AnyObject = msg_send![class!(NSOperationQueue), mainQueue];
        let _: *mut AnyObject = msg_send![
            center,
            addObserverForName: NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
            object: std::ptr::null::<AnyObject>(),
            queue: queue,
            usingBlock: &*block
        ];
    }
}

/// Takes the app out of the Dock and the app switcher, for a headless run.
pub fn hide_dock_icon() {
    // NSApplicationActivationPolicyAccessory
    const ACCESSORY: isize = 1;
    // SAFETY: GPUI has started NSApplication on this, the main thread.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: Bool = msg_send![app, setActivationPolicy: ACCESSORY];
    }
}

/// The Dock badge's label, for logs in demos.
pub fn dock_badge() -> String {
    // SAFETY: As in `set_dock_badge`. `badgeLabel` is an NSString or nil.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let tile: *mut AnyObject = msg_send![app, dockTile];
        let label: *mut AnyObject = msg_send![tile, badgeLabel];
        if label.is_null() {
            return String::new();
        }
        let text: *const std::ffi::c_char = msg_send![label, UTF8String];
        if text.is_null() {
            return String::new();
        }
        std::ffi::CStr::from_ptr(text)
            .to_string_lossy()
            .into_owned()
    }
}

/// Whether the app runs from a bundle with an identifier. Notification Center only takes
/// notifications from one, and `UNUserNotificationCenter` raises an exception without one, so
/// a bare `target/debug/fluxmail` logs notifications instead of showing them.
fn has_bundle_identifier() -> bool {
    // SAFETY: `mainBundle` always exists, and `bundleIdentifier` is an NSString or nil.
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        let identifier: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        !identifier.is_null()
    }
}

/// Shows new mail in Notification Center unless the user is reading the window, as Electron's
/// `showNewMail` does.
pub fn show_new_mail(window_active: bool, title: &str, body: &str) {
    let idle = idle_state();
    if should_notify(window_active, idle) {
        notify(title, body);
    } else {
        log::debug!("new mail notification skipped: the window is in front and {idle:?}");
    }
}

/// Posts a notification to Notification Center. The first one asks the user for permission, as
/// Electron's first notification does.
fn notify(title: &str, body: &str) {
    if !has_bundle_identifier() {
        // The title and body name the sender and subject, which stay out of logs.
        log::info!("a new mail notification wasn't shown outside an app bundle");
        return;
    }
    static AUTHORIZATION_REQUESTED: AtomicBool = AtomicBool::new(false);
    const ALERT: usize = 1 << 2;
    const SOUND: usize = 1 << 1;
    // SAFETY: The app has a bundle identifier, so the notification center exists. Every object
    // is created here on the main thread and handed to UserNotifications, which retains it.
    unsafe {
        let center: *mut AnyObject =
            msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
        let _: () = msg_send![center, setDelegate: &**notification_delegate()];
        if !AUTHORIZATION_REQUESTED.swap(true, Ordering::Relaxed) {
            let done = RcBlock::new(|granted: Bool, _error: *mut AnyObject| {
                if !granted.as_bool() {
                    log::info!("new mail notifications are turned off for Fluxmail");
                }
            });
            let _: () = msg_send![
                center,
                requestAuthorizationWithOptions: ALERT | SOUND,
                completionHandler: &*done
            ];
        }
        let content: Allocated<AnyObject> = msg_send![class!(UNMutableNotificationContent), alloc];
        let content: Retained<AnyObject> = msg_send![content, init];
        let _: () = msg_send![&*content, setTitle: &*ns_string(title)];
        let _: () = msg_send![&*content, setBody: &*ns_string(body)];
        let sound: *mut AnyObject = msg_send![class!(UNNotificationSound), defaultSound];
        let _: () = msg_send![&*content, setSound: sound];
        let uuid: *mut AnyObject = msg_send![class!(NSUUID), UUID];
        let identifier: *mut AnyObject = msg_send![uuid, UUIDString];
        let request: *mut AnyObject = msg_send![
            class!(UNNotificationRequest),
            requestWithIdentifier: identifier,
            content: &*content,
            trigger: std::ptr::null::<AnyObject>()
        ];
        let done = RcBlock::new(|error: *mut AnyObject| {
            if !error.is_null() {
                log::warn!("Notification Center didn't take a new mail notification");
            }
        });
        let _: () =
            msg_send![center, addNotificationRequest: request, withCompletionHandler: &*done];
    }
}

/// Lets a notification show while Fluxmail is the active app, as Electron's do: Notification
/// Center only shows them then if its delegate says to, and the shell notifies in front only
/// when the computer is idle or locked. A click on one brings the window forward, as in Electron.
fn notification_delegate() -> &'static Retained<AnyObject> {
    extern "C" fn will_present(
        _: &AnyObject,
        _: Sel,
        _: *mut AnyObject,
        _: *mut AnyObject,
        handler: &Block<dyn Fn(usize)>,
    ) {
        const SOUND: usize = 1 << 1;
        const LIST: usize = 1 << 3;
        const BANNER: usize = 1 << 4;
        handler.call((BANNER | LIST | SOUND,));
    }

    extern "C" fn clicked(
        _: &AnyObject,
        _: Sel,
        _: *mut AnyObject,
        _: *mut AnyObject,
        handler: &Block<dyn Fn()>,
    ) {
        // SAFETY: Notification Center calls this on the main thread, where AppKit is running.
        // `windows` is an NSArray of NSWindow.
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let windows: *mut AnyObject = msg_send![app, windows];
            let count: usize = msg_send![windows, count];
            for index in 0..count {
                let window: *mut AnyObject = msg_send![windows, objectAtIndex: index];
                let minimized: Bool = msg_send![window, isMiniaturized];
                if minimized.as_bool() {
                    let _: () = msg_send![window, deminiaturize: std::ptr::null::<AnyObject>()];
                }
                let _: () = msg_send![window, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
            }
            let _: () = msg_send![app, activateIgnoringOtherApps: Bool::YES];
        }
        handler.call(());
    }

    struct Delegate(Retained<AnyObject>);
    // SAFETY: The delegate has no state, and the center calls it on the main thread.
    unsafe impl Send for Delegate {}
    unsafe impl Sync for Delegate {}

    static DELEGATE: OnceLock<Delegate> = OnceLock::new();
    &DELEGATE
        .get_or_init(|| {
            let mut builder = ClassBuilder::new(c"FluxmailNotificationDelegate", class!(NSObject))
                .expect("the class is only registered here");
            // SAFETY: The function matches
            // `-userNotificationCenter:willPresentNotification:withCompletionHandler:`.
            unsafe {
                builder.add_method(
                    sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:),
                    will_present as extern "C" fn(_, _, _, _, _),
                );
                // SAFETY: The function matches
                // `-userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:`.
                builder.add_method(
                    sel!(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:),
                    clicked as extern "C" fn(_, _, _, _, _),
                );
            }
            let class: &'static AnyClass = builder.register();
            // SAFETY: The class was built from NSObject above.
            let delegate = unsafe {
                let delegate: Allocated<AnyObject> = msg_send![class, alloc];
                let delegate: Retained<AnyObject> = msg_send![delegate, init];
                delegate
            };
            Delegate(delegate)
        })
        .0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifies_as_electron_does() {
        for idle in [IdleState::Active, IdleState::Idle, IdleState::Locked] {
            assert!(should_notify(false, idle));
        }
        assert!(!should_notify(true, IdleState::Active));
        assert!(should_notify(true, IdleState::Idle));
        assert!(should_notify(true, IdleState::Locked));
    }
}
