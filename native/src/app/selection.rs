//! Checked conversations, as the Electron renderer's thread list keeps them. A checkbox on each
//! row and one in the header pick conversations apart from the one that is open. While any are
//! checked, the header counts them and offers the actions that fit the mailbox, and `e`, `#` and
//! `u` act on them instead of the open conversation.

use std::collections::HashSet;

use gpui::{
    ClickEvent, Context, ElementId, IntoElement, MouseButton, Rgba, Window, div, prelude::*, px,
    svg,
};
use serde_json::{Value, json};

use super::{
    MailWindow,
    actions::{can_mark_spam, can_move, delete_label, move_action, move_label},
    icon_button, icon_button_with,
    menu::MenuItem,
};
use crate::{model::ThreadSummary, theme::Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CheckState {
    Unchecked,
    Mixed,
    Checked,
}

impl MailWindow {
    /// The checked rows, in list order.
    pub(super) fn checked_rows(&self) -> Vec<usize> {
        self.threads
            .iter()
            .enumerate()
            .filter(|(_, thread)| self.checked.contains(&thread.key()))
            .map(|(index, _)| index)
            .collect()
    }

    fn check_state(&self) -> CheckState {
        check_state(self.checked_rows().len(), self.threads.len())
    }

    pub(super) fn toggle_checked(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.get(index) else {
            return;
        };
        let key = thread.key();
        if !self.checked.remove(&key) {
            self.checked.insert(key);
        }
        log::debug!("{} checked", self.checked_rows().len());
        cx.notify();
    }

    /// Checks every row in the list, or clears them all when every one is checked.
    pub(super) fn toggle_check_all(&mut self, cx: &mut Context<Self>) {
        if self.check_state() == CheckState::Checked {
            self.checked.clear();
        } else {
            self.checked
                .extend(self.threads.iter().map(ThreadSummary::key));
        }
        log::debug!("{} checked", self.checked_rows().len());
        cx.notify();
    }

    /// Forgets checked rows that left the list.
    pub(super) fn prune_checked(&mut self) {
        let keys: HashSet<String> = self.threads.iter().map(ThreadSummary::key).collect();
        self.checked.retain(|key| keys.contains(key));
    }

    pub(super) fn act_on_checked(&mut self, action: Value, cx: &mut Context<Self>) {
        let threads = self.checked_threads();
        self.act_on(threads, action, cx);
    }

    /// The checked conversations, in list order.
    pub(super) fn checked_threads(&self) -> Vec<ThreadSummary> {
        self.checked_rows()
            .into_iter()
            .map(|index| self.threads[index].clone())
            .collect()
    }

    /// The header checkbox, then either the mailbox title and Refresh or, while rows are checked,
    /// their count and actions.
    pub(super) fn render_title_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = self.theme;
        let checked = self.checked_rows();
        let state = check_state(checked.len(), self.threads.len());
        let view = self.view();
        let header_check = checkbox(
            "select-all",
            state,
            30.,
            theme,
            cx.listener(|this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.toggle_check_all(cx);
            }),
        );
        let row = div()
            // Lined up with the rows' checkboxes.
            .pl(px(14.))
            .pr(px(16.))
            .pb(px(10.))
            .flex()
            .items_center()
            .gap(px(if checked.is_empty() { 10. } else { 7. }))
            .border_b_1()
            .border_color(theme.hairline_soft)
            .child(header_check);
        if checked.is_empty() {
            return row
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(20.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(theme.ink)
                        .child(self.list_title()),
                )
                .child(icon_button_with(
                    "refresh",
                    super::sync::refresh_icon(self.syncing || self.view_syncing, theme),
                    theme,
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.refresh(&super::Refresh, window, cx)
                    }),
                ));
        }
        let some_unread = checked.iter().any(|&index| self.threads[index].unread);
        let (read_label, read_icon, read_action) = if some_unread {
            ("Mark read", "icons/mail-open.svg", "markRead")
        } else {
            ("Mark unread", "icons/mail.svg", "markUnread")
        };
        row.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(10.))
                .font_weight(gpui::FontWeight(520.))
                .text_color(theme.muted)
                .child(format!("{} selected", checked.len())),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .when(can_move(view), |actions| {
                    actions.child(icon_button(
                        move_label(view),
                        if view == "trash" {
                            "icons/undo-2.svg"
                        } else {
                            "icons/archive.svg"
                        },
                        theme.ink_soft,
                        theme,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.act_on_checked(move_action(view), cx);
                        }),
                    ))
                })
                .when_some(
                    self.delete_action_for(&self.checked_threads()),
                    |actions, action| {
                        actions.child(icon_button(
                            delete_label(view),
                            "icons/trash.svg",
                            theme.ink_soft,
                            theme,
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.act_on_checked(action.clone(), cx);
                            }),
                        ))
                    },
                )
                .child(icon_button(
                    read_label,
                    read_icon,
                    theme.ink_soft,
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.act_on_checked(json!({ "type": read_action }), cx);
                    }),
                ))
                .when(!self.available_labels().is_empty(), |actions| {
                    actions.child(icon_button(
                        "Apply label",
                        "icons/tag.svg",
                        theme.ink_soft,
                        theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            let items = this.label_menu(false);
                            this.open_menu(items, true, window, cx);
                        }),
                    ))
                })
                .when(can_mark_spam(view), |actions| {
                    actions.child(icon_button(
                        "More actions",
                        "icons/ellipsis.svg",
                        theme.ink_soft,
                        theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            let spam = MenuItem::new(
                                "Mark as spam",
                                Some("icons/shield-exclamation-point.svg"),
                                |this, _, cx| {
                                    this.act_on_checked(
                                        json!({ "type": "move", "folder": "spam" }),
                                        cx,
                                    );
                                },
                            );
                            this.open_menu(vec![spam], true, window, cx);
                        }),
                    ))
                }),
        )
    }
}

fn check_state(checked: usize, rows: usize) -> CheckState {
    if checked == 0 {
        CheckState::Unchecked
    } else if checked == rows {
        CheckState::Checked
    } else {
        CheckState::Mixed
    }
}

/// A checkbox like Electron's `SelectionCheckbox`: a 15-point box in a 20-point wide target.
pub(super) fn checkbox(
    id: impl Into<ElementId>,
    state: CheckState,
    height: f32,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let filled = state != CheckState::Unchecked;
    let faded = |color: Rgba, alpha: f32| Rgba { a: alpha, ..color };
    div()
        .id(id)
        .group("checkbox")
        .w(px(20.))
        .h(px(height))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        // Keeps the press from the window's focus handling and from the row, which would
        // otherwise arm its own click and stop counting as hovered while the box is held,
        // hiding the row's buttons if the pointer moves before release.
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_click(event, window, cx);
        })
        .child(
            div()
                .size(px(15.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_1()
                .when(filled, |indicator| {
                    indicator
                        .border_color(theme.accent)
                        .bg(theme.accent)
                        .group_hover("checkbox", |indicator| {
                            indicator
                                .border_color(theme.accent_hover)
                                .bg(theme.accent_hover)
                        })
                        .child(
                            svg()
                                .path(if state == CheckState::Checked {
                                    "icons/check.svg"
                                } else {
                                    "icons/minus.svg"
                                })
                                .size(px(12.))
                                .text_color(gpui::white()),
                        )
                })
                .when(!filled, |indicator| {
                    indicator
                        .border_color(faded(theme.muted, 0.58))
                        .bg(faded(theme.paper, 0.7))
                        .group_hover("checkbox", |indicator| {
                            indicator.border_color(faded(theme.ink_soft, 0.68))
                        })
                }),
        )
}
