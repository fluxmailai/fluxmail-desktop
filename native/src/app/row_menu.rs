//! The thread list's right-click menu, with the entries of the Electron app's
//! `threadContextMenuEntries`. It acts on the checked conversations when the row is one of them,
//! and otherwise on the row alone, without opening it.

use gpui::{Context, Pixels, Point, Window};
use serde_json::{Value, json};

use super::{
    MailWindow, ThreadSummary, ThreadTarget,
    actions::{can_mark_spam, can_move, delete_label, move_action, move_label},
    compose::ReplyKind,
    menu::MenuItem,
};

/// Runs `action` on `targets`, for a menu entry.
fn act(
    targets: &[ThreadSummary],
    action: Value,
) -> impl Fn(&mut MailWindow, &mut Window, &mut Context<MailWindow>) + 'static {
    let targets = targets.to_vec();
    move |this, _, cx| this.act_on(targets.clone(), action.clone(), cx)
}

impl MailWindow {
    pub(super) fn open_row_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.threads.get(index).cloned() else {
            return;
        };
        window.focus(&self.focus, cx);
        let key = row.key();
        let targets: Vec<ThreadSummary> = if self.checked.contains(&key) {
            self.checked_rows()
                .into_iter()
                .map(|index| self.threads[index].clone())
                .collect()
        } else {
            vec![row.clone()]
        };
        log::debug!(
            "row menu opened on row {index} for {} conversations",
            targets.len()
        );
        let items = self.row_menu_items(&key, &targets, position);
        self.open_context_menu(items, position, Some(key), cx);
    }

    fn row_menu_items(
        &self,
        row: &str,
        targets: &[ThreadSummary],
        position: Point<Pixels>,
    ) -> Vec<MenuItem> {
        let view = self.view();
        let mut items = Vec::new();
        if targets.len() > 1 {
            items.push(MenuItem::heading(format!(
                "{} conversations",
                targets.len()
            )));
        }
        // Drafts open in their own editor, so only sent and received mail can be answered here.
        if let [thread] = targets
            && !thread.draft
            && !thread.pending_send
            && view != "drafts"
            && view != "scheduled"
        {
            for (label, icon, shortcut, kind) in [
                ("Reply", "icons/reply.svg", "R", ReplyKind::Reply),
                ("Reply all", "icons/reply-all.svg", "A", ReplyKind::ReplyAll),
                ("Forward", "icons/forward.svg", "F", ReplyKind::Forward),
            ] {
                let key = thread.key();
                items.push(
                    MenuItem::new(label, Some(icon), move |this, window, cx| {
                        this.reply_from_row(&key, kind, window, cx)
                    })
                    .shortcut(shortcut),
                );
            }
            items.push(MenuItem::separator());
        }
        if can_move(view) {
            let icon = if view == "trash" {
                "icons/undo-2.svg"
            } else {
                "icons/archive.svg"
            };
            items.push(
                MenuItem::new(
                    move_label(view),
                    Some(icon),
                    act(targets, move_action(view)),
                )
                .shortcut("E"),
            );
        }
        if let Some(action) = self.delete_action_for(targets) {
            let danger = action["type"] == "delete";
            items.push(
                MenuItem::new(
                    delete_label(view),
                    Some("icons/trash.svg"),
                    act(targets, action),
                )
                .shortcut("#")
                .danger(danger),
            );
        }
        items.push(MenuItem::separator());
        let (read_label, read_icon, read_action) = if targets.iter().any(|thread| thread.unread) {
            ("Mark as read", "icons/mail-open.svg", "markRead")
        } else {
            ("Mark as unread", "icons/mail.svg", "markUnread")
        };
        items.push(
            MenuItem::new(
                read_label,
                Some(read_icon),
                act(targets, json!({ "type": read_action })),
            )
            .shortcut("U"),
        );
        let (star_label, star_action) = if targets.iter().all(|thread| thread.starred) {
            ("Unstar", "unstar")
        } else {
            ("Star", "star")
        };
        items.push(
            MenuItem::new(
                star_label,
                Some("icons/star.svg"),
                act(targets, json!({ "type": star_action })),
            )
            .shortcut("S"),
        );
        let labels = self.available_labels();
        if !labels.is_empty() {
            // Electron's Label submenu opens beside the menu. Here its labels take the menu's place.
            let (row, targets) = (row.to_string(), targets.to_vec());
            items.push(MenuItem::new(
                "Label",
                Some("icons/tag.svg"),
                move |this, _, cx| {
                    let items = label_items(&labels, &targets);
                    this.open_context_menu(items, position, Some(row.clone()), cx);
                },
            ));
        }
        if can_mark_spam(view) {
            items.push(MenuItem::new(
                "Mark as spam",
                Some("icons/shield-exclamation-point.svg"),
                act(targets, json!({ "type": "move", "folder": "spam" })),
            ));
        }
        items
    }

    /// Opens a reply under the row's conversation, opening it first if it isn't open.
    fn reply_from_row(
        &mut self,
        key: &str,
        kind: ReplyKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.threads.iter().position(|thread| thread.key() == key) else {
            return;
        };
        if self.reply_ready_for(&self.threads[index]) {
            self.open_reply(kind, window, cx);
            return;
        }
        log::debug!("replying once the conversation opens");
        let open = self.selected.as_deref() == Some(key);
        self.pending_reply = Some((ThreadTarget::of(&self.threads[index]), kind));
        if !open {
            self.select_index(index, cx);
        }
    }
}

/// The labels the conversations can have, each checked when all of them have it already, which
/// takes it off instead.
fn label_items(labels: &[String], targets: &[ThreadSummary]) -> Vec<MenuItem> {
    labels
        .iter()
        .map(|label| {
            let applied = targets.iter().all(|thread| thread.labels.contains(label));
            let action = if applied { "removeLabels" } else { "addLabels" };
            MenuItem::new(
                label.clone(),
                None,
                act(targets, json!({ "type": action, "labels": [label] })),
            )
            .checked(applied)
        })
        .collect()
}
