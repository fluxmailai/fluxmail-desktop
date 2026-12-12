//! A tooltip in the Electron app's `.tooltip-bubble` style: a dark label, and the shortcut in a
//! key cap beside it. It sits below and to the right of the pointer, clear of the arrow, as a
//! macOS tooltip does.

use gpui::{
    AnyView, App, AppContext as _, Context, FontWeight, IntoElement, ParentElement as _, Render,
    Rgba, SharedString, Styled as _, Window, div, px,
};

/// How far the arrow pointer reaches right of and below its tip.
const POINTER_WIDTH: f32 = 8.;
const POINTER_HEIGHT: f32 = 18.;

pub(super) struct Tooltip {
    text: SharedString,
    shortcut: Option<SharedString>,
}

impl Tooltip {
    /// A builder for `.tooltip()` on an element.
    pub(super) fn build(
        text: impl Into<SharedString>,
        shortcut: Option<&'static str>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        move |_, cx| {
            let text = text.clone();
            cx.new(|_| Tooltip {
                text,
                shortcut: shortcut.map(SharedString::from),
            })
            .into()
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let white = |alpha: f32| Rgba {
            r: 1.,
            g: 1.,
            b: 1.,
            a: alpha,
        };
        // GPUI puts a tooltip's corner at the pointer, so the bubble keeps its distance itself.
        div().pl(px(POINTER_WIDTH)).pt(px(POINTER_HEIGHT)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .px(px(7.))
                .py(px(5.))
                .bg(gpui::rgb(0x292d35))
                .text_color(gpui::white())
                .text_size(px(11.))
                .font_weight(FontWeight(520.))
                .font_family(".SystemUIFont")
                .child(self.text.clone())
                .children(self.shortcut.clone().map(|shortcut| {
                    div()
                        .px(px(4.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(white(0.14))
                        .bg(white(0.1))
                        .text_color(white(0.74))
                        .text_size(px(10.))
                        .font_weight(FontWeight(560.))
                        .child(shortcut)
                })),
        )
    }
}
