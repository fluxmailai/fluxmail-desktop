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
pub unsafe fn click(window: &AnyObject, x: f64, y: f64, content_height: f64) {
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
        for kind in [LEFT_MOUSE_DOWN, LEFT_MOUSE_UP] {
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

unsafe fn window_number(window: &AnyObject) -> isize {
    unsafe { msg_send![window, windowNumber] }
}
