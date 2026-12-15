//! AppKit key and mouse events for scripted demos. They go to the window with `sendEvent:`, as if
//! the user typed or clicked, so a recording covers the path through the responder chain and
//! AppKit's hit testing, such as keys typed while the reading pane has keyboard input or a click
//! over the reading pane. AppKit drops clicks sent to a window that isn't on screen, as in a
//! headless run, so there a click goes straight to the view under the point, found by the same
//! hit test.

use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};

use crate::web_view::ns_string;

const LEFT_MOUSE_DOWN: usize = 1;
const LEFT_MOUSE_UP: usize = 2;
const MOUSE_MOVED: usize = 5;
const LEFT_MOUSE_DRAGGED: usize = 6;
const KEY_DOWN: usize = 10;
const KEY_UP: usize = 11;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

// SAFETY: Matches CoreGraphics' `CGPoint`, two doubles on 64-bit macOS.
unsafe impl objc2::Encode for CGPoint {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

/// The ANSI key code for a lowercase letter, which AppKit and WebKit read alongside its text.
fn key_code(character: char) -> Option<u16> {
    const LETTERS: &str = "asdfhgzxcv_bqweryt";
    if let Some(index) = LETTERS.find(character) {
        return (character != '_').then_some(index as u16);
    }
    Some(match character {
        'o' => 31,
        'u' => 32,
        'i' => 34,
        'p' => 35,
        'l' => 37,
        'j' => 38,
        'k' => 40,
        'n' => 45,
        'm' => 46,
        _ => return None,
    })
}

/// Types lowercase letters, one key down and up each. Returns false for a key it can't type.
///
/// # Safety
/// `window` must be a live `NSWindow`, used on the main thread.
pub unsafe fn press(window: &AnyObject, character: char) -> bool {
    let Some(code) = key_code(character) else {
        return false;
    };
    let text = ns_string(&character.to_string());
    unsafe {
        for kind in [KEY_DOWN, KEY_UP] {
            let event: Option<Retained<AnyObject>> = msg_send![
                class!(NSEvent),
                keyEventWithType: kind,
                location: CGPoint { x: 0., y: 0. },
                modifierFlags: 0usize,
                timestamp: 0f64,
                windowNumber: window_number(window),
                context: std::ptr::null::<AnyObject>(),
                characters: &*text,
                charactersIgnoringModifiers: &*text,
                isARepeat: false,
                keyCode: code
            ];
            if let Some(event) = event {
                let _: () = msg_send![window, sendEvent: &*event];
            }
        }
    }
    true
}

/// Sends the action of the menu bar item whose shortcut is Command and this letter, as the item
/// would once chosen: up the responder chain from the window's first responder, then to the app,
/// whose delegate hands `copy:` and the like to GPUI. A capture keeps the window from becoming
/// key, so typed keys never reach the menu there. This skips the item's validation and the key's
/// route through the views before the menu, so it shows that the item exists and that the focused
/// view takes its action, not that a typed key gets to it. Returns false if no item has the
/// shortcut or nothing took the action.
///
/// # Safety
/// `window` must be a live `NSWindow`, used on the main thread.
pub unsafe fn choose_menu_shortcut(window: &AnyObject, character: char) -> bool {
    const COMMAND: usize = 1 << 20;
    const MODIFIERS: usize = 0xffff_0000;
    unsafe fn find(menu: &AnyObject, key: &str) -> Option<Retained<AnyObject>> {
        unsafe {
            let count: isize = msg_send![menu, numberOfItems];
            for index in 0..count {
                let item: Retained<AnyObject> = msg_send![menu, itemAtIndex: index];
                let submenu: Option<Retained<AnyObject>> = msg_send![&*item, submenu];
                if let Some(found) = submenu.and_then(|submenu| find(&submenu, key)) {
                    return Some(found);
                }
                let equivalent: Retained<AnyObject> = msg_send![&*item, keyEquivalent];
                let mask: usize = msg_send![&*item, keyEquivalentModifierMask];
                let utf8: *const std::ffi::c_char = msg_send![&*equivalent, UTF8String];
                let equivalent = std::ffi::CStr::from_ptr(utf8).to_string_lossy();
                if equivalent == key && mask & MODIFIERS == COMMAND {
                    return Some(item);
                }
            }
            None
        }
    }
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let menu: Option<Retained<AnyObject>> = msg_send![&*app, mainMenu];
        let Some(item) = menu.and_then(|menu| find(&menu, &character.to_string())) else {
            log::info!("demo: no menu item has cmd-{character}");
            return false;
        };
        let action: Option<objc2::runtime::Sel> = msg_send![&*item, action];
        let Some(action) = action else { return false };
        let responder: Option<Retained<AnyObject>> = msg_send![window, firstResponder];
        let Some(responder) = responder else {
            return false;
        };
        let mut performed: bool = msg_send![&*responder, tryToPerform: action, with: &*item];
        if !performed {
            performed = msg_send![
                &*app,
                sendAction: action,
                to: std::ptr::null::<AnyObject>(),
                from: &*item
            ];
        }
        log::info!(
            "demo: cmd-{character} chose {} ({performed})",
            action.name().to_string_lossy()
        );
        performed
    }
}

/// Moves the pointer, as far as the window knows, to a point in its content, in points from its
/// top left corner. The event goes to the view under the point, as AppKit's tracking would send
/// it, so hover styles and tooltips appear there.
///
/// # Safety
/// `window` must be a live `NSWindow`, used on the main thread.
pub unsafe fn point(window: &AnyObject, x: f64, y: f64, content_height: f64) {
    let location = CGPoint {
        x,
        y: content_height - y,
    };
    unsafe {
        let content: Retained<AnyObject> = msg_send![window, contentView];
        let view: Option<Retained<AnyObject>> = msg_send![&*content, hitTest: location];
        let event: Option<Retained<AnyObject>> = msg_send![
            class!(NSEvent),
            mouseEventWithType: MOUSE_MOVED,
            location: location,
            modifierFlags: 0usize,
            timestamp: 0f64,
            windowNumber: window_number(window),
            context: std::ptr::null::<AnyObject>(),
            eventNumber: 0isize,
            clickCount: 0isize,
            pressure: 0f32
        ];
        if let (Some(view), Some(event)) = (view, event) {
            let _: () = msg_send![&*view, mouseMoved: &*event];
        }
    }
}

/// Clicks at a point in the window's content, in points from its top left corner.
///
/// # Safety
/// `window` must be a live `NSWindow`, used on the main thread.
pub unsafe fn click(window: &AnyObject, x: f64, y: f64, content_height: f64, clicks: isize) {
    // AppKit measures window locations from the bottom left corner.
    let location = CGPoint {
        x,
        y: content_height - y,
    };
    unsafe {
        let visible: bool = msg_send![window, isVisible];
        let target: Option<Retained<AnyObject>> = if visible {
            None
        } else {
            // The content view's superview, the frame view, measures points as the window does.
            let content: Retained<AnyObject> = msg_send![window, contentView];
            msg_send![&*content, hitTest: location]
        };
        // A double click is two presses, the second counting two, as AppKit reports them.
        let presses = (1..=clicks.max(1))
            .flat_map(|count| [(LEFT_MOUSE_DOWN, count), (LEFT_MOUSE_UP, count)]);
        for (kind, count) in presses {
            let event: Option<Retained<AnyObject>> = msg_send![
                class!(NSEvent),
                mouseEventWithType: kind,
                location: location,
                modifierFlags: 0usize,
                timestamp: 0f64,
                windowNumber: window_number(window),
                context: std::ptr::null::<AnyObject>(),
                eventNumber: 0isize,
                clickCount: count,
                pressure: 1f32
            ];
            let Some(event) = event else { continue };
            match &target {
                Some(view) if kind == LEFT_MOUSE_DOWN => {
                    let _: () = msg_send![&**view, mouseDown: &*event];
                }
                Some(view) => {
                    let _: () = msg_send![&**view, mouseUp: &*event];
                }
                None if !visible => {}
                None => {
                    let _: () = msg_send![window, sendEvent: &*event];
                }
            }
        }
    }
}

/// One step of a drag at a point in the window's content, in points from its top left corner:
/// the press, a move with the button down, or the release. Like a click, it goes to the window
/// when it's on screen and otherwise to the view under the point.
///
/// # Safety
/// `window` must be a live `NSWindow`, used on the main thread.
pub unsafe fn drag(window: &AnyObject, phase: DragPhase, x: f64, y: f64, content_height: f64) {
    let location = CGPoint {
        x,
        y: content_height - y,
    };
    let kind = match phase {
        DragPhase::Down => LEFT_MOUSE_DOWN,
        DragPhase::Move => LEFT_MOUSE_DRAGGED,
        DragPhase::Up => LEFT_MOUSE_UP,
    };
    unsafe {
        let visible: bool = msg_send![window, isVisible];
        let event: Option<Retained<AnyObject>> = msg_send![
            class!(NSEvent),
            mouseEventWithType: kind,
            location: location,
            modifierFlags: 0usize,
            timestamp: 0f64,
            windowNumber: window_number(window),
            context: std::ptr::null::<AnyObject>(),
            eventNumber: 0isize,
            clickCount: 1isize,
            pressure: 1f32
        ];
        let Some(event) = event else { return };
        if visible {
            let _: () = msg_send![window, sendEvent: &*event];
            return;
        }
        let content: Retained<AnyObject> = msg_send![window, contentView];
        let view: Option<Retained<AnyObject>> = msg_send![&*content, hitTest: location];
        let Some(view) = view else { return };
        match phase {
            DragPhase::Down => {
                let _: () = msg_send![&*view, mouseDown: &*event];
            }
            DragPhase::Move => {
                let _: () = msg_send![&*view, mouseDragged: &*event];
            }
            DragPhase::Up => {
                let _: () = msg_send![&*view, mouseUp: &*event];
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum DragPhase {
    Down,
    Move,
    Up,
}

unsafe fn window_number(window: &AnyObject) -> isize {
    unsafe { msg_send![window, windowNumber] }
}
