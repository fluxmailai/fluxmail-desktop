//! The buttons over a list row under the pointer, as in the Electron app's `ThreadRow`: the
//! view's move (Archive, or Restore in Trash), Mark read or unread, and Star. Each acts on that
//! row alone, without opening it.

use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _,
    Styled as _, div, px, svg,
};
use serde_json::{Value, json};

use super::{
    MailWindow, Theme,
    actions::{can_move, move_action, move_label},
    tooltip::Tooltip,
};

const TOP: f32 = 31.;
const RIGHT: f32 = 7.;
const PADDING: f32 = 2.;
const BUTTON: f32 = 25.;
const ICON: f32 = 15.;
/// The list row's own right padding.
const ROW_PADDING: f32 = 14.;
/// How far the star reaches past the row's padding, which the subject line leaves free.
pub(super) const STAR_ROOM: f32 = RIGHT + PADDING + BUTTON - ROW_PADDING;

/// A starred row's star when the pointer is elsewhere, drawn where the Star button is, so the
/// buttons appear around it on hover without it moving.
pub(super) fn resting_star(theme: Theme) -> impl IntoElement {
    div()
        .absolute()
        .top(px(TOP + PADDING))
        .right(px(RIGHT + PADDING))
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .path("icons/star-fill.svg")
                .size(px(ICON))
                .text_color(theme.gold),
        )
}

struct RowAction {
    id: &'static str,
    icon: &'static str,
    label: String,
    shortcut: &'static str,
    action: Value,
    /// A starred conversation's star, drawn filled and gold.
    active: bool,
}

impl MailWindow {
    pub(super) fn render_row_actions(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let thread = &self.threads[index];
        let view = self.view();
        let mut buttons = Vec::new();
        if can_move(view) {
            buttons.push(RowAction {
                id: "row-move",
                icon: if view == "trash" {
                    "icons/undo-2.svg"
                } else {
                    "icons/archive.svg"
                },
                label: format!("{} conversation", move_label(view)),
                shortcut: "E",
                action: move_action(view),
                active: false,
            });
        }
        let (icon, label, action) = if thread.unread {
            ("icons/mail-open.svg", "Mark conversation read", "markRead")
        } else {
            ("icons/mail.svg", "Mark conversation unread", "markUnread")
        };
        buttons.push(RowAction {
            id: "row-read",
            icon,
            label: label.into(),
            shortcut: "U",
            action: json!({ "type": action }),
            active: false,
        });
        buttons.push(RowAction {
            id: "row-star",
            icon: if thread.starred {
                "icons/star-fill.svg"
            } else {
                "icons/star.svg"
            },
            label: if thread.starred {
                "Unstar conversation"
            } else {
                "Star conversation"
            }
            .into(),
            shortcut: "S",
            action: json!({ "type": if thread.starred { "unstar" } else { "star" } }),
            active: thread.starred,
        });
        div()
            .absolute()
            .top(px(TOP))
            .right(px(RIGHT))
            .flex()
            .items_center()
            .gap(px(1.))
            .p(px(PADDING))
            .rounded(px(9.))
            .bg(Rgba {
                a: 0.94,
                ..theme.paper
            })
            .shadow_sm()
            // A press anywhere on the bar is the bar's alone, including its padding and the gaps
            // between buttons, which a press near a button's edge easily lands in. If it reached
            // the row, the row would open the conversation on release. On a button it would also
            // arm the row's own click, so the row would stop counting as hovered while the button
            // is held, and the slightest pointer movement before release would take these buttons
            // away, losing the button's click. The window still takes keyboard focus, as the
            // press would have given it on its way up.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .children(buttons.into_iter().map(|button| {
                let thread = thread.clone();
                let group = SharedString::from(button.id);
                let color = if button.active {
                    theme.gold
                } else {
                    theme.muted_faint
                };
                let hover_color = if button.active { theme.gold } else { theme.ink };
                div()
                    .id((button.id, index))
                    .group(group.clone())
                    .size(px(BUTTON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .hover(|button| button.bg(theme.field_strong))
                    .tooltip(Tooltip::build(button.label, Some(button.shortcut)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        // Keeps the click from the row too, which the bar's press handler already
                        // does for the press itself.
                        cx.stop_propagation();
                        this.act_on(vec![thread.clone()], button.action.clone(), cx);
                    }))
                    .child(
                        svg()
                            .path(button.icon)
                            .size(px(ICON))
                            .text_color(color)
                            .group_hover(group, |icon| icon.text_color(hover_color)),
                    )
            }))
            .into_any_element()
    }
}
