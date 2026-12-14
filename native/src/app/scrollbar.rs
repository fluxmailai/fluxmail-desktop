//! An overlay scrollbar in the Electron app's `OverlayScrollbar` style: a thin thumb over the
//! right edge of a scrolling area that shows while the pointer is over the area or drags the
//! thumb, and that can be dragged to scroll.
//!
//! It paints after the area's content, so it reads the scroll offset and size the content laid
//! out in the same frame and never trails a scroll by a frame.

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Div, ElementId, HitboxBehavior, IntoElement,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Rgba,
    ScrollHandle, Styled as _, Window, canvas, div, point, prelude::*, px, quad, size,
};

/// The thumb's width, including the clear border around the part that's drawn.
const WIDTH: f32 = 8.;
const BORDER: f32 = 2.;
const MIN_HEIGHT: f32 = 28.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Thumb {
    pub top: f32,
    pub height: f32,
}

/// Where the thumb sits in a track as tall as the viewport, as the Electron app's
/// `calculateScrollThumb` places it. None when the content fits.
pub(super) fn thumb(viewport: f32, content: f32, scroll_top: f32) -> Option<Thumb> {
    if viewport <= 0. || content <= viewport {
        return None;
    }
    let height = (viewport * viewport / content)
        .max(MIN_HEIGHT)
        .min(viewport);
    let travel = viewport - height;
    let max_scroll = content - viewport;
    Some(Thumb {
        top: scroll_top.clamp(0., max_scroll) / max_scroll * travel,
        height,
    })
}

/// The scroll offset for a thumb dragged `moved` points from where a drag started at
/// `start_scroll`.
pub(super) fn dragged_scroll(viewport: f32, content: f32, start_scroll: f32, moved: f32) -> f32 {
    let Some(thumb) = thumb(viewport, content, start_scroll) else {
        return 0.;
    };
    let max_scroll = content - viewport;
    let travel = viewport - thumb.height;
    if travel <= 0. {
        return start_scroll.clamp(0., max_scroll);
    }
    (start_scroll + moved * max_scroll / travel).clamp(0., max_scroll)
}

#[derive(Clone, Copy, Default)]
struct State {
    /// The pointer's y and the scroll offset where a drag of the thumb started.
    drag: Option<(Pixels, Pixels)>,
    /// What the last frame drew, so a move that changes it draws again.
    shown: bool,
    thumb_hovered: bool,
}

/// `content`, which `handle` scrolls, with the scrollbar over it. Size the returned element as
/// the scrolling area, and `content` to fill it.
pub(super) fn with_scrollbar(
    id: impl Into<ElementId>,
    content: impl IntoElement,
    handle: &ScrollHandle,
    muted: Rgba,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    div()
        .relative()
        .child(content)
        .child(overlay_scrollbar(id, handle.clone(), muted, window, cx))
}

/// The scrollbar for the area that `handle` scrolls. Place it over that area, after it, with the
/// same bounds.
pub(super) fn overlay_scrollbar(
    id: impl Into<ElementId>,
    handle: ScrollHandle,
    muted: Rgba,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let state = window.use_keyed_state(id, cx, |_, _| State::default());
    canvas(
        {
            let handle = handle.clone();
            move |bounds, window, _| {
                let viewport = f32::from(bounds.size.height);
                let content = viewport + f32::from(handle.max_offset().y);
                let thumb = thumb(viewport, content, -f32::from(handle.offset().y))?;
                let area = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                // Over the thumb, rows under it don't take clicks or show hover, but the wheel
                // still scrolls the list.
                let thumb_bounds = Bounds::new(
                    point(bounds.right() - px(WIDTH), bounds.top() + px(thumb.top)),
                    size(px(WIDTH), px(thumb.height)),
                );
                let thumb_hitbox =
                    window.insert_hitbox(thumb_bounds, HitboxBehavior::BlockMouseExceptScroll);
                Some((area, thumb_hitbox, viewport, content))
            }
        },
        move |_, prepaint, window, cx| {
            let Some((area, thumb_hitbox, viewport, content)) = prepaint else {
                state.update(cx, |state, _| {
                    *state = State::default();
                });
                return;
            };
            let dragging = state.read(cx).drag.is_some();
            // Unlike `is_hovered`, this stays true after a key press, so the thumb stays up while
            // the keyboard scrolls the area, as Electron's does.
            let thumb_hovered = thumb_hitbox.should_handle_scroll(window);
            let shown = dragging || area.should_handle_scroll(window) || thumb_hovered;
            state.update(cx, |state, _| {
                state.shown = shown;
                state.thumb_hovered = thumb_hovered;
            });
            if shown {
                let alpha = if dragging || thumb_hovered { 0.48 } else { 0.3 };
                let inset = px(BORDER);
                let drawn = Bounds::new(
                    thumb_hitbox.bounds.origin + point(inset, inset),
                    thumb_hitbox.bounds.size - size(inset * 2., inset * 2.),
                );
                window.paint_quad(quad(
                    drawn,
                    drawn.size.width / 2.,
                    Rgba { a: alpha, ..muted },
                    px(0.),
                    gpui::transparent_black(),
                    Default::default(),
                ));
                window.set_cursor_style(CursorStyle::Arrow, &thumb_hitbox);
            }

            window.on_mouse_event({
                let state = state.clone();
                let thumb_hitbox = thumb_hitbox.clone();
                let handle = handle.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && thumb_hitbox.should_handle_scroll(window)
                    {
                        let start = (event.position.y, -handle.offset().y);
                        state.update(cx, |state, _| state.drag = Some(start));
                        window.prevent_default();
                        cx.stop_propagation();
                        window.refresh();
                    }
                }
            });
            // The drag goes on while the pointer leaves the thumb or the list.
            window.on_mouse_event({
                let state = state.clone();
                move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let current = *state.read(cx);
                    if let Some((start_y, start_scroll)) = current.drag {
                        if event.pressed_button != Some(MouseButton::Left) {
                            // The button went up where no release reached the window.
                            state.update(cx, |state, _| state.drag = None);
                        } else {
                            let scroll = dragged_scroll(
                                viewport,
                                content,
                                f32::from(start_scroll),
                                f32::from(event.position.y - start_y),
                            );
                            let offset = handle.offset();
                            handle.set_offset(point(offset.x, px(-scroll)));
                            cx.stop_propagation();
                        }
                        window.refresh();
                        return;
                    }
                    let thumb_hovered = thumb_hitbox.should_handle_scroll(window);
                    let shown = area.should_handle_scroll(window) || thumb_hovered;
                    if shown != current.shown || thumb_hovered != current.thumb_hovered {
                        window.refresh();
                    }
                }
            });
            window.on_mouse_event({
                let state = state.clone();
                move |_: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && state.read(cx).drag.is_some() {
                        state.update(cx, |state, _| state.drag = None);
                        window.refresh();
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, _, window, cx| {
                let current = *state.read(cx);
                if current.drag.is_none() && current.shown {
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_when_the_content_fits() {
        assert_eq!(thumb(500., 500., 0.), None);
        assert_eq!(thumb(500., 300., 0.), None);
        assert_eq!(thumb(0., 300., 0.), None);
    }

    #[test]
    fn sizes_the_thumb_to_the_share_of_content_in_view() {
        assert_eq!(
            thumb(500., 1000., 0.),
            Some(Thumb {
                top: 0.,
                height: 250.
            })
        );
        assert_eq!(
            thumb(500., 1000., 500.),
            Some(Thumb {
                top: 250.,
                height: 250.
            })
        );
    }

    #[test]
    fn keeps_a_long_list_thumb_big_enough_to_grab() {
        let thumb = thumb(500., 100_000., 99_500.).unwrap();
        assert_eq!(thumb.height, MIN_HEIGHT);
        assert_eq!(thumb.top, 500. - MIN_HEIGHT);
    }

    #[test]
    fn drags_scroll_in_proportion_and_stop_at_the_ends() {
        // A 250-point thumb travels 250 points across 500 points of scroll.
        assert_eq!(dragged_scroll(500., 1000., 0., 125.), 250.);
        assert_eq!(dragged_scroll(500., 1000., 250., -500.), 0.);
        assert_eq!(dragged_scroll(500., 1000., 250., 500.), 500.);
    }
}
