//! The toasts in the window's bottom right corner, and how they move as the Electron app's
//! `ToastStack` moves them: a new toast rises in, one that goes fades out showing what it last
//! said, the toasts around them slide to their new places instead of jumping, and a toast that
//! shows something new, such as a second action's message, fades its contents in. A toast that
//! comes back while it fades out settles back in from where it was. With Reduce Motion on, every
//! toast appears and goes at once, as GPUI draws an animation's end state then.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ClickEvent, Context, ElementId, FontWeight,
    IntoElement, Pixels, SharedString, Task, Window, div, prelude::*, px,
};

use super::MailWindow;
use crate::theme::Theme;

/// `toast-in` in the Electron app's styles.css.
const ENTER: Duration = Duration::from_millis(340);
/// `toast-out`, and `TOAST_EXIT_MS` in ToastStack.tsx.
const EXIT: Duration = Duration::from_millis(180);
/// `MOVE_DURATION_MS` in ToastStack.tsx: how long the toasts around one that comes or goes take
/// to slide to their new places.
const MOVE: Duration = Duration::from_millis(260);
/// `toast-body-in`: a toast's contents when it shows something new.
const CHANGE: Duration = Duration::from_millis(160);
/// `toast-return`: a toast that comes back while it fades out.
const RETURN: Duration = Duration::from_millis(160);
/// The space between toasts.
const GAP: f32 = 8.;
/// A toast's height until one has been drawn: a line of 13-point text and its padding.
const FALLBACK_HEIGHT: f32 = 37.;

pub(super) type Handler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A toast to draw.
pub(super) struct ToastEntry {
    /// Stays the same while the toast is up, even when its message changes.
    pub key: SharedString,
    /// Changes whenever the toast shows something new, such as a later action's message.
    pub version: SharedString,
    pub text: SharedString,
    /// A button such as Undo.
    pub action: Option<(&'static str, Handler)>,
    pub on_dismiss: Handler,
}

/// What a toast showed when it was last drawn, so it can fade out showing the same.
#[derive(Clone)]
struct Picture {
    key: SharedString,
    version: SharedString,
    text: SharedString,
    action: Option<&'static str>,
}

impl Picture {
    fn of(entry: &ToastEntry) -> Self {
        Self {
            key: entry.key.clone(),
            version: entry.version.clone(),
            text: entry.text.clone(),
            action: entry.action.as_ref().map(|(label, _)| *label),
        }
    }
}

/// A toast fading out.
struct Leaving {
    picture: Picture,
    /// The toast it sat below, so it leaves from where it was.
    after: Option<SharedString>,
    /// Takes it away once it has faded out and the toasts around it have slid into its place.
    _remove: Task<()>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Arrival {
    /// It rose in.
    Entered,
    /// It came back while it faded out.
    Returned,
}

#[derive(Default)]
pub(super) struct ToastMotion {
    /// The toasts that were up when they were last drawn, top first.
    drawn: Vec<Picture>,
    leaving: Vec<Leaving>,
    arrivals: HashMap<SharedString, Arrival>,
    /// What each toast showed when it arrived, so it fades its contents in when that changes.
    first_versions: HashMap<SharedString, SharedString>,
    /// Each toast's height as last drawn, which the space it takes grows from and shrinks to.
    heights: Rc<RefCell<HashMap<SharedString, Pixels>>>,
}

/// One place in the stack.
enum Slot<'a> {
    Up(&'a ToastEntry),
    Leaving(&'a Picture),
}

impl Slot<'_> {
    fn key(&self) -> &SharedString {
        match self {
            Slot::Up(entry) => &entry.key,
            Slot::Leaving(picture) => &picture.key,
        }
    }
}

impl MailWindow {
    /// The toasts, with the ones that are going still fading out where they were.
    pub(super) fn render_toast_stack(
        &mut self,
        entries: Vec<ToastEntry>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.track_toasts(&entries, cx);
        if entries.is_empty() && self.toast_motion.leaving.is_empty() {
            return None;
        }
        let motion = &self.toast_motion;
        let theme = self.theme;
        let slots = place_leaving(&entries, &motion.leaving);
        let measured_heights = motion.heights.borrow();
        let height_of = |key: &SharedString| {
            measured_heights
                .get(key)
                .or_else(|| measured_heights.values().next())
                .map_or(FALLBACK_HEIGHT, |height| height.as_f32())
        };
        let mut stack = div()
            .absolute()
            .bottom(px(18.))
            .right(px(20.))
            .flex()
            .flex_col()
            .items_end();
        for slot in slots {
            let key = slot.key().clone();
            // The space the toast takes, with the gap above it, so the toasts above it move as
            // the space grows and shrinks. The toast sits at its bottom and keeps its own size.
            // The gap grows and shrinks with it, since padding would otherwise hold it open.
            let full = height_of(&key) + GAP;
            let heights = motion.heights.clone();
            let measured = key.clone();
            let place = div()
                .flex()
                .flex_col()
                .items_end()
                .justify_end()
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(bounds) = bounds.first() {
                        heights
                            .borrow_mut()
                            .insert(measured.clone(), bounds.size.height);
                    }
                });
            let element = match slot {
                Slot::Up(entry) => {
                    let changed = motion.first_versions.get(&key) != Some(&entry.version);
                    let card = toast_card(
                        theme,
                        &entry.text,
                        entry
                            .action
                            .as_ref()
                            .map(|(label, handler)| (*label, Some(handler.clone()))),
                        Some(entry.on_dismiss.clone()),
                        changed.then(|| id("toast-change", &key, &entry.version)),
                    );
                    let place = place.pt(px(GAP));
                    if motion.arrivals.get(&key) == Some(&Arrival::Returned) {
                        place
                            .child(card.with_animation(
                                id("toast-return", &key, ""),
                                Animation::new(RETURN).with_easing(standard),
                                |card, delta| card.opacity(0.85 + 0.15 * delta),
                            ))
                            .into_any_element()
                    } else {
                        place
                            .child(card.with_animation(
                                id("toast-in", &key, ""),
                                Animation::new(ENTER).with_easing(cubic_bezier(0.16, 1., 0.3, 1.)),
                                |card, delta| card.opacity(delta).top(px(14. * (1. - delta))),
                            ))
                            .with_animation(
                                id("toast-grow", &key, ""),
                                Animation::new(MOVE).with_easing(standard),
                                move |place, delta| {
                                    if delta >= 1. {
                                        place
                                    } else {
                                        place.pt(px(GAP * delta)).h(px(full * delta))
                                    }
                                },
                            )
                            .into_any_element()
                    }
                }
                Slot::Leaving(picture) => {
                    // Only a picture of what was there: its buttons do nothing.
                    let card = toast_card(
                        theme,
                        &picture.text,
                        picture.action.map(|label| (label, None)),
                        None,
                        None,
                    )
                    .with_animation(
                        id("toast-out", &key, ""),
                        Animation::new(EXIT).with_easing(cubic_bezier(0.4, 0., 1., 1.)),
                        |card, delta| card.opacity(1. - delta).top(px(6. * delta)),
                    );
                    place
                        .pt(px(GAP))
                        .h(px(full))
                        .child(card)
                        .with_animations(
                            id("toast-close", &key, ""),
                            vec![
                                Animation::new(EXIT),
                                Animation::new(MOVE).with_easing(standard),
                            ],
                            move |place, index, delta| {
                                if index == 0 {
                                    place
                                } else {
                                    place.pt(px(GAP * (1. - delta))).h(px(full * (1. - delta)))
                                }
                            },
                        )
                        .into_any_element()
                }
            };
            stack = stack.child(element);
        }
        Some(stack.into_any_element())
    }

    /// Notes which toasts arrived, came back or went since the stack was last drawn. One that
    /// went fades out where it was, unless Reduce Motion is on.
    fn track_toasts(&mut self, entries: &[ToastEntry], cx: &mut Context<Self>) {
        let reduce_motion = cx.reduce_motion();
        let motion = &mut self.toast_motion;
        let present: HashSet<&SharedString> = entries.iter().map(|entry| &entry.key).collect();
        let mut gone = Vec::new();
        let mut above = None;
        for picture in &motion.drawn {
            if present.contains(&picture.key) {
                above = Some(picture.key.clone());
            } else {
                gone.push((picture.clone(), above.clone()));
            }
        }
        for entry in entries {
            if let Some(index) = motion
                .leaving
                .iter()
                .position(|leaving| leaving.picture.key == entry.key)
            {
                let leaving = motion.leaving.remove(index);
                motion.arrivals.insert(entry.key.clone(), Arrival::Returned);
                motion
                    .first_versions
                    .insert(entry.key.clone(), leaving.picture.version);
            } else if !motion.arrivals.contains_key(&entry.key) {
                motion.arrivals.insert(entry.key.clone(), Arrival::Entered);
                motion
                    .first_versions
                    .insert(entry.key.clone(), entry.version.clone());
            }
        }
        for (picture, after) in gone {
            motion.arrivals.remove(&picture.key);
            motion.first_versions.remove(&picture.key);
            if reduce_motion {
                motion.heights.borrow_mut().remove(&picture.key);
                continue;
            }
            let key = picture.key.clone();
            let remove = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(EXIT + MOVE).await;
                this.update(cx, |this, cx| {
                    let motion = &mut this.toast_motion;
                    // A toast that came back has dropped this task along with its `Leaving`.
                    motion.leaving.retain(|leaving| leaving.picture.key != key);
                    motion.heights.borrow_mut().remove(&key);
                    cx.notify();
                })
                .ok();
            });
            motion.leaving.push(Leaving {
                picture,
                after,
                _remove: remove,
            });
        }
        motion.drawn = entries.iter().map(Picture::of).collect();
    }
}

/// An animation's ID for one toast. `version` tells apart one change to it from the next.
fn id(name: &str, key: &str, version: &str) -> ElementId {
    ElementId::Name(format!("{name}-{key}-{version}").into())
}

/// Puts each toast that is going back where it was: below the toast it sat under, in the same
/// order, as Electron's `placeLeavingToasts` does.
fn place_leaving<'a>(entries: &'a [ToastEntry], leaving: &'a [Leaving]) -> Vec<Slot<'a>> {
    let mut slots: Vec<Slot> = entries.iter().map(Slot::Up).collect();
    let mut waiting: Vec<&Leaving> = leaving.iter().collect();
    while !waiting.is_empty() {
        let mut unplaced = Vec::new();
        for entry in &waiting {
            let below = entry
                .after
                .as_ref()
                .and_then(|after| slots.iter().position(|slot| slot.key() == after));
            // It sat under a toast that is going too and isn't placed yet.
            if let Some(after) = &entry.after
                && below.is_none()
                && waiting.iter().any(|other| &other.picture.key == after)
            {
                unplaced.push(*entry);
                continue;
            }
            let mut index = below.map_or(0, |below| below + 1);
            // Toasts that went together keep their order.
            while matches!(slots.get(index), Some(Slot::Leaving(_))) {
                index += 1;
            }
            slots.insert(index, Slot::Leaving(&entry.picture));
        }
        // Each toast sits under one above it, so this can't loop, but don't spin if it did.
        if unplaced.len() == waiting.len() {
            slots.extend(unplaced.iter().map(|entry| Slot::Leaving(&entry.picture)));
            break;
        }
        waiting = unplaced;
    }
    slots
}

/// A toast: its message, a button such as Undo when `action` is given, and one that dismisses
/// it. Without handlers it is only a picture, which lets clicks through. With `change`, the
/// contents fade in under that animation ID.
fn toast_card(
    theme: Theme,
    text: &SharedString,
    action: Option<(&'static str, Option<Handler>)>,
    on_dismiss: Option<Handler>,
    change: Option<ElementId>,
) -> gpui::Div {
    let interactive = on_dismiss.is_some();
    let contents = div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(text.clone())
        .children(action.map(|(label, on_click)| {
            let button = div()
                .id("action")
                // The hover background reaches past the text without moving it or making the
                // toast bigger.
                .px(px(7.))
                .py(px(3.))
                .mx(px(-7.))
                .my(px(-3.))
                .rounded(px(6.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::rgb(0x9eb7ff))
                .child(label);
            match on_click {
                Some(on_click) => button
                    .hover(|button| button.bg(gpui::rgba(0xffffff29)))
                    .on_click(move |event, window, cx| on_click(event, window, cx)),
                None => button,
            }
        }))
        .child({
            let button = div()
                .id("dismiss")
                .text_color(gpui::rgb(0xb5b5b5))
                .child("×");
            match on_dismiss {
                Some(on_dismiss) => button
                    .hover(|button| button.text_color(gpui::rgb(0xf5f5f5)))
                    .on_click(move |event, window, cx| on_dismiss(event, window, cx)),
                None => button,
            }
        });
    let contents = match change {
        Some(change) => contents
            .with_animation(
                change,
                Animation::new(CHANGE).with_easing(standard),
                |contents, delta| {
                    contents
                        .opacity(0.25 + 0.75 * delta)
                        .relative()
                        .top(px(2. * (1. - delta)))
                },
            )
            .into_any_element(),
        None => contents.into_any_element(),
    };
    let card = div()
        .relative()
        .flex_none()
        .px(px(16.))
        .py(px(10.))
        .rounded(px(10.))
        .shadow_lg()
        .bg(if theme.dark {
            theme.field
        } else {
            gpui::rgb(0x232323)
        })
        .text_color(gpui::rgb(0xf5f5f5))
        .text_size(px(13.))
        .child(contents);
    if interactive { card.occlude() } else { card }
}

/// `MOVE_EASING` and the other `cubic-bezier(0.2, 0, 0, 1)` curves in the Electron app.
fn standard(delta: f32) -> f32 {
    cubic_bezier(0.2, 0., 0., 1.)(delta)
}

/// CSS's `cubic-bezier()` timing function: the curve's y where its x is `delta`.
pub(super) fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 {
    // Each coordinate is a cubic in t with ends at 0 and 1.
    let curve = |a: f32, b: f32, t: f32| {
        let u = 1. - t;
        3. * u * u * t * a + 3. * u * t * t * b + t * t * t
    };
    let slope = |a: f32, b: f32, t: f32| {
        let u = 1. - t;
        3. * u * u * a + 6. * u * t * (b - a) + 3. * t * t * (1. - b)
    };
    move |delta: f32| {
        if delta <= 0. {
            return 0.;
        }
        if delta >= 1. {
            return 1.;
        }
        // Newton's method, falling back to bisection where the curve is flat.
        let mut t = delta;
        for _ in 0..8 {
            let error = curve(x1, x2, t) - delta;
            let derivative = slope(x1, x2, t);
            if error.abs() < 1e-5 || derivative.abs() < 1e-6 {
                break;
            }
            t = (t - error / derivative).clamp(0., 1.);
        }
        if (curve(x1, x2, t) - delta).abs() > 1e-4 {
            let (mut low, mut high) = (0., 1.);
            for _ in 0..30 {
                t = (low + high) / 2.;
                if curve(x1, x2, t) < delta {
                    low = t;
                } else {
                    high = t;
                }
            }
        }
        curve(y1, y2, t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str) -> ToastEntry {
        let handler: Handler = Rc::new(|_, _, _| {});
        ToastEntry {
            key: key.to_string().into(),
            version: "1".into(),
            text: key.to_string().into(),
            action: None,
            on_dismiss: handler,
        }
    }

    fn leaving(key: &str, after: Option<&str>) -> Leaving {
        Leaving {
            picture: Picture::of(&entry(key)),
            after: after.map(|after| after.to_string().into()),
            _remove: Task::ready(()),
        }
    }

    fn keys(slots: &[Slot]) -> Vec<String> {
        slots
            .iter()
            .map(|slot| match slot {
                Slot::Up(entry) => entry.key.to_string(),
                Slot::Leaving(picture) => format!("~{}", picture.key),
            })
            .collect()
    }

    #[test]
    fn leaves_going_toasts_where_they_were() {
        let entries = [entry("a"), entry("c")];
        // `b` sat under `a`, `d` and `e` under `c`, `e` under `d`, and `top` above them all.
        let going = [
            leaving("e", Some("d")),
            leaving("b", Some("a")),
            leaving("d", Some("c")),
            leaving("top", None),
        ];
        assert_eq!(
            keys(&place_leaving(&entries, &going)),
            ["~top", "a", "~b", "c", "~d", "~e"]
        );
    }

    #[test]
    fn eases_as_css_does() {
        let ease = cubic_bezier(0.25, 0.1, 0.25, 1.);
        // CSS's `ease`, against values browsers compute.
        assert!((ease(0.5) - 0.8024).abs() < 1e-3);
        assert!((ease(0.25) - 0.4085).abs() < 1e-3);
        assert_eq!(ease(0.), 0.);
        assert_eq!(ease(1.), 1.);
        let linear = cubic_bezier(0., 0., 1., 1.);
        assert!((linear(0.3) - 0.3).abs() < 1e-4);
        // Out of the Electron app's curves, every value stays between 0 and 1 and grows.
        let mut last = 0.;
        for step in 0..=100 {
            let value = standard(step as f32 / 100.);
            assert!((0. ..=1.).contains(&value) && value >= last - 1e-5);
            last = value;
        }
    }
}
