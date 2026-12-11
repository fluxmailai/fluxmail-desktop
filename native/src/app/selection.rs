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

use super::{MailWindow, icon_button, menu::MenuItem};
use crate::{
    model::{ModifyResult, ThreadTarget},
    theme::Theme,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CheckState {
    Unchecked,
    Mixed,
    Checked,
}

/// What Archive does in a mailbox, as Electron's `mailboxMoveAction` says: Trash restores, Spam
/// moves to the archive, and everywhere else archives.
pub(super) fn move_action(view: &str) -> Value {
    match view {
        "trash" => json!({ "type": "untrash" }),
        "spam" => json!({ "type": "move", "folder": "archive" }),
        _ => json!({ "type": "archive" }),
    }
}

fn move_label(view: &str) -> &'static str {
    if view == "trash" {
        "Restore"
    } else {
        "Archive"
    }
}

/// Scheduled mail can only be canceled, so it has no Archive or Restore.
pub(super) fn can_move(view: &str) -> bool {
    view != "scheduled"
}

fn can_mark_spam(view: &str) -> bool {
    !matches!(view, "scheduled" | "spam")
}

/// What Trash does in a mailbox, as Electron's `mailboxDeleteAction` says. In Trash it deletes
/// for good, which the shell doesn't offer yet, so there it does nothing.
pub(super) fn delete_action(view: &str) -> Option<Value> {
    match view {
        "drafts" | "scheduled" => Some(json!({ "type": "discardDraft" })),
        "trash" => None,
        _ => Some(json!({ "type": "trash" })),
    }
}

fn delete_label(view: &str) -> &'static str {
    match view {
        "drafts" => "Discard draft",
        "scheduled" => "Cancel and discard",
        _ => "Trash",
    }
}

/// Electron's `shouldOptimisticallyRemoveFromView`: actions whose conversations leave the list
/// before the mail service answers.
fn removes_from_view(view: &str, action: &str) -> bool {
    matches!(
        (view, action),
        ("inbox", "archive")
            | ("drafts" | "scheduled", "discardDraft")
            | ("trash", "untrash" | "delete")
    )
}

/// Electron's `shouldClearSelectedThread`: actions that close the open conversation when it is
/// one of the targets.
fn closes_open_thread(view: &str, action: &str) -> bool {
    removes_from_view(view, action) || matches!(action, "trash" | "delete")
}

/// The toast after an action that can be undone, as Electron's `actionSuccessMessage` words it.
pub(super) fn action_success_message(action: &str, count: usize) -> String {
    let conversations = format!("{count} conversations");
    let (one, many) = match action {
        "markRead" => ("Marked as read", "marked as read"),
        "markUnread" => ("Marked as unread", "marked as unread"),
        "star" => ("Starred", "starred"),
        "unstar" => ("Unstarred", "unstarred"),
        "archive" => ("Archived", "archived"),
        "trash" => ("Moved to Trash", "moved to Trash"),
        "untrash" => ("Moved to Inbox", "moved to Inbox"),
        "move" => ("Conversation moved", "moved"),
        "addLabels" | "removeLabels" => {
            return if count == 1 {
                "Labels updated".into()
            } else {
                format!("Labels updated for {conversations}")
            };
        }
        _ => ("Conversation updated", "updated"),
    };
    if count == 1 {
        one.into()
    } else {
        format!("{conversations} {many}")
    }
}

impl MailWindow {
    /// The checked rows, in list order.
    fn checked_rows(&self) -> Vec<usize> {
        self.threads
            .iter()
            .enumerate()
            .filter(|(_, thread)| self.checked.contains(&thread.id))
            .map(|(index, _)| index)
            .collect()
    }

    pub(super) fn has_checked(&self) -> bool {
        self.threads
            .iter()
            .any(|thread| self.checked.contains(&thread.id))
    }

    fn check_state(&self) -> CheckState {
        check_state(self.checked_rows().len(), self.threads.len())
    }

    pub(super) fn toggle_checked(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.get(index) else {
            return;
        };
        if !self.checked.remove(&thread.id) {
            self.checked.insert(thread.id.clone());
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
                .extend(self.threads.iter().map(|thread| thread.id.clone()));
        }
        log::debug!("{} checked", self.checked_rows().len());
        cx.notify();
    }

    /// Forgets checked rows that left the list.
    pub(super) fn prune_checked(&mut self) {
        let ids: HashSet<&str> = self
            .threads
            .iter()
            .map(|thread| thread.id.as_str())
            .collect();
        self.checked.retain(|id| ids.contains(id.as_str()));
    }

    /// Acts on the checked conversations as the Electron renderer's `modify` does: some actions
    /// take them out of the list at once, the open conversation closes when the action moves it
    /// away, and the list reloads once the mail service has answered. Returns false when none
    /// are checked.
    pub(super) fn act_on_checked(&mut self, action: Value, cx: &mut Context<Self>) -> bool {
        let rows = self.checked_rows();
        if rows.is_empty() {
            return false;
        }
        let kind = action["type"].as_str().unwrap_or_default().to_string();
        let view = self.view();
        let ids: HashSet<String> = rows
            .iter()
            .map(|&index| self.threads[index].id.clone())
            .collect();
        let targets: Vec<ThreadTarget> = rows
            .iter()
            .map(|&index| ThreadTarget {
                account_id: self.threads[index].account_id.clone(),
                thread_id: self.threads[index].id.clone(),
            })
            .collect();
        let count = targets.len();
        let open = self.selected.clone().filter(|id| ids.contains(id));
        let removes = removes_from_view(view, &kind);
        let previous_checked = self.checked.clone();
        log::debug!("{kind} on {count} checked conversations");
        if removes {
            self.threads.retain(|thread| !ids.contains(&thread.id));
            self.checked.retain(|id| !ids.contains(id));
            if open.is_some() {
                self.close_thread(cx);
            }
        }
        if matches!(kind.as_str(), "markRead" | "markUnread") {
            for thread in &mut self.threads {
                if ids.contains(&thread.id) {
                    thread.unread = kind == "markUnread";
                }
            }
        }
        let undoable = !matches!(kind.as_str(), "delete" | "discardDraft");
        let request = self.bridge.request::<ModifyResult>(
            "fluxmail:mail:modify",
            json!({ "targets": targets, "action": action, "undoable": undoable }),
        );
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(result) => {
                        if let Some(token) = result.undo_token {
                            this.show_toast(action_success_message(&kind, count), Some(token), cx);
                        }
                        this.checked.retain(|id| !ids.contains(id));
                        if this.view() == view
                            && closes_open_thread(view, &kind)
                            && open.is_some()
                            && this.selected == open
                        {
                            this.close_thread(cx);
                        }
                    }
                    Err(error) => {
                        if removes && this.view() == view {
                            this.checked = previous_checked;
                        }
                        this.show_toast(error.to_string(), None, cx);
                    }
                }
                this.reload_threads(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
        true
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
                        .child(if self.query.is_some() {
                            "Search"
                        } else {
                            self.mailbox.title()
                        }),
                )
                .child(icon_button(
                    "refresh",
                    "icons/refresh-cw.svg",
                    theme.ink_soft,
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
                .when_some(delete_action(view), |actions, action| {
                    actions.child(icon_button(
                        delete_label(view),
                        "icons/trash.svg",
                        theme.ink_soft,
                        theme,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.act_on_checked(action.clone(), cx);
                        }),
                    ))
                })
                .child(icon_button(
                    read_label,
                    read_icon,
                    theme.ink_soft,
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.act_on_checked(json!({ "type": read_action }), cx);
                    }),
                ))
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
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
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
                    indicator.border_color(theme.accent).bg(theme.accent).child(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_actions_per_mailbox_as_electron_does() {
        assert_eq!(move_action("trash")["type"], "untrash");
        assert_eq!(move_action("spam")["folder"], "archive");
        assert_eq!(move_action("search")["type"], "archive");
        assert!(!can_move("scheduled"));
        assert_eq!(delete_action("drafts").unwrap()["type"], "discardDraft");
        assert_eq!(delete_action("scheduled").unwrap()["type"], "discardDraft");
        assert!(delete_action("trash").is_none());
        assert_eq!(delete_action("starred").unwrap()["type"], "trash");
        assert!(!can_mark_spam("spam") && !can_mark_spam("scheduled") && can_mark_spam("inbox"));
    }

    #[test]
    fn removes_rows_only_where_electron_does() {
        assert!(removes_from_view("inbox", "archive"));
        assert!(!removes_from_view("search", "archive"));
        assert!(!removes_from_view("inbox", "trash"));
        assert!(removes_from_view("trash", "untrash"));
        assert!(removes_from_view("drafts", "discardDraft"));
        assert!(closes_open_thread("inbox", "trash"));
        assert!(!closes_open_thread("inbox", "markRead"));
    }

    #[test]
    fn words_toasts_as_electron_does() {
        assert_eq!(action_success_message("archive", 1), "Archived");
        assert_eq!(
            action_success_message("archive", 3),
            "3 conversations archived"
        );
        assert_eq!(
            action_success_message("trash", 2),
            "2 conversations moved to Trash"
        );
        assert_eq!(action_success_message("markRead", 1), "Marked as read");
        assert_eq!(action_success_message("move", 1), "Conversation moved");
        assert_eq!(action_success_message("move", 4), "4 conversations moved");
        assert_eq!(
            action_success_message("addLabels", 2),
            "Labels updated for 2 conversations"
        );
    }
}
