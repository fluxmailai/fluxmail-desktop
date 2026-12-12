//! Acting on conversations, as the Electron renderer's `modify` does for both the open
//! conversation and the checked ones: what each action does in each mailbox, which rows leave the
//! list before the mail service answers, and the toast once it has.

use std::collections::HashSet;

use anyhow::Context as _;
use futures::{FutureExt, future::try_join_all};
use gpui::{AppContext as _, Context};
use serde_json::{Value, json};

use super::MailWindow;
use crate::model::{ModifyResult, ThreadSummary, ThreadTarget};

/// What Archive does in a mailbox, as Electron's `mailboxMoveAction` says: Trash restores, Spam
/// moves to the archive, and everywhere else archives.
pub(super) fn move_action(view: &str) -> Value {
    match view {
        "trash" => json!({ "type": "untrash" }),
        "spam" => json!({ "type": "move", "folder": "archive" }),
        _ => json!({ "type": "archive" }),
    }
}

pub(super) fn move_label(view: &str) -> &'static str {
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

pub(super) fn can_mark_spam(view: &str) -> bool {
    !matches!(view, "scheduled" | "spam")
}

/// What Trash does in a mailbox, as Electron's `mailboxDeleteAction` says. In Trash it deletes
/// for good, but only when every account involved allows that (`permanent`).
pub(super) fn delete_action(view: &str, permanent: bool) -> Option<Value> {
    match view {
        "drafts" | "scheduled" => Some(json!({ "type": "discardDraft" })),
        "trash" => permanent.then(|| json!({ "type": "delete" })),
        _ => Some(json!({ "type": "trash" })),
    }
}

pub(super) fn delete_label(view: &str) -> &'static str {
    match view {
        "drafts" => "Discard draft",
        "scheduled" => "Cancel and discard",
        "trash" => "Delete permanently",
        _ => "Trash",
    }
}

/// The question before deleting for good, as Electron's `permanentDeletePrompt` asks it.
pub(super) fn permanent_delete_prompt(count: usize) -> String {
    if count == 1 {
        "Delete this conversation permanently? This cannot be undone.".into()
    } else {
        format!("Delete {count} conversations permanently? This cannot be undone.")
    }
}

/// Electron's `shouldOptimisticallyRemoveFromView`: actions whose conversations leave the list
/// before the mail service answers.
pub(super) fn removes_from_view(view: &str, action: &str) -> bool {
    matches!(
        (view, action),
        ("inbox", "archive")
            | ("drafts" | "scheduled", "discardDraft")
            | ("trash", "untrash" | "delete")
    )
}

/// Electron's `shouldClearSelectedThread`: actions that close the open conversation when it is
/// one of the targets.
pub(super) fn closes_open_thread(view: &str, action: &str) -> bool {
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

/// The row to open after archiving row `index`, as Electron's `nextThreadAfterArchive` picks it:
/// the one below, or the one above at the end of the list.
fn next_after(ids: &[&str], index: usize) -> Option<String> {
    ids.get(index + 1)
        .or_else(|| index.checked_sub(1).and_then(|above| ids.get(above)))
        .map(|id| id.to_string())
}

impl MailWindow {
    /// The open conversation's row, once it has loaded. Actions wait for it, so a key never acts
    /// on a conversation other than the one on screen.
    pub(super) fn open_row(&self) -> Option<usize> {
        let index = self.selected_index()?;
        self.shows(&self.threads[index]).then_some(index)
    }

    /// The open conversation, once it has loaded: its row, or the row as it was when it opened
    /// if a background reload has since taken it out of the list.
    pub(super) fn open_target(&self) -> Option<ThreadSummary> {
        if let Some(index) = self.open_row() {
            return Some(self.threads[index].clone());
        }
        let summary = self.open_summary.as_ref()?;
        (self.selected.as_ref() == Some(&summary.key()) && self.shows(summary))
            .then(|| summary.clone())
    }

    /// The checked rows, or the open conversation when none are checked, as the Electron app's
    /// keyboard shortcuts pick them.
    pub(super) fn key_targets(&self) -> Vec<ThreadSummary> {
        let checked = self.checked_threads();
        if checked.is_empty() {
            self.open_target().into_iter().collect()
        } else {
            checked
        }
    }

    /// What Trash does to `threads` in this mailbox. In Trash, deleting for good needs every
    /// conversation's account to allow it, as the Electron app checks.
    pub(super) fn delete_action_for<'a>(
        &self,
        threads: impl IntoIterator<Item = &'a ThreadSummary>,
    ) -> Option<Value> {
        let accounts = self
            .bootstrap
            .as_ref()
            .map(|bootstrap| bootstrap.accounts.as_slice())
            .unwrap_or_default();
        let mut threads = threads.into_iter().peekable();
        let permanent = threads.peek().is_some()
            && threads.all(|thread| {
                accounts.iter().any(|account| {
                    account.id == thread.account_id && account.can_permanently_delete
                })
            });
        delete_action(self.view(), permanent)
    }

    pub(super) fn act_on_open(&mut self, action: Value, cx: &mut Context<Self>) {
        let threads = self.open_target().into_iter().collect();
        self.act_on(threads, action, cx);
    }

    /// Acts on `threads` as the Electron renderer's `modify` does. Some actions take the rows out
    /// of the list at once, and archiving the open conversation opens the next one if Settings
    /// ask for it. Once the mail service answers, the toast offers Undo, the rows are unchecked,
    /// the open conversation closes if the action moved it away, and the list reloads. If it
    /// fails, the removed rows come back.
    pub(super) fn act_on(
        &mut self,
        threads: Vec<ThreadSummary>,
        action: Value,
        cx: &mut Context<Self>,
    ) {
        if threads.is_empty() {
            return;
        }
        if action["type"] == "delete" {
            return self.confirm_delete(threads, action, cx);
        }
        self.modify(threads, action, cx);
    }

    /// Asks before deleting for good, as the Electron app does, and deletes if the user agrees.
    fn confirm_delete(
        &mut self,
        threads: Vec<ThreadSummary>,
        action: Value,
        cx: &mut Context<Self>,
    ) {
        // The prompt needs the window, which may be busy with the event that got here.
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let answer = cx
                .update_window(window, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        let prompt = permanent_delete_prompt(threads.len());
                        this.ask(&prompt, &["Delete", "Cancel"], window, cx)
                    })
                })
                .ok()
                .and_then(Result::ok);
            let Some(answer) = answer else {
                return;
            };
            if answer.await == Some(0) {
                this.update(cx, |this, cx| this.modify(threads, action, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Runs an action the user has settled on.
    fn modify(&mut self, threads: Vec<ThreadSummary>, action: Value, cx: &mut Context<Self>) {
        let kind = action["type"].as_str().unwrap_or_default().to_string();
        let view = self.view();
        let context = self.list_context;
        let keys: HashSet<String> = threads.iter().map(ThreadSummary::key).collect();
        let count = threads.len();
        let open = self.selected.clone().filter(|key| keys.contains(key));
        // An action that closes the open conversation waits for its draft to save, or for the
        // user to drop an unsent reply, as the Electron app's `modify` does.
        if open.is_some() && closes_open_thread(view, &kind) {
            let (threads, action) = (threads.clone(), action.clone());
            let act = move |this: &mut Self, cx: &mut Context<Self>| {
                this.modify(threads, action, cx);
            };
            if self.wait_to_leave(act, cx) {
                return;
            }
        }
        let removes = removes_from_view(view, &kind);
        let open_next = self
            .bootstrap
            .as_ref()
            .is_some_and(|bootstrap| bootstrap.preferences.open_next_after_archive);
        let next = if open_next && kind == "archive" && removes && count == 1 && open.is_some() {
            let all: Vec<String> = self.threads.iter().map(ThreadSummary::key).collect();
            let all: Vec<&str> = all.iter().map(String::as_str).collect();
            all.iter()
                .position(|key| *key == threads[0].key())
                .and_then(|index| next_after(&all, index))
        } else {
            None
        };
        let request = if view == "scheduled" && kind == "discardDraft" {
            // As in the Electron app, canceling a scheduled message deletes only its draft, not
            // other drafts in the same conversation.
            let deletes: Option<Vec<_>> = threads
                .iter()
                .map(|thread| {
                    let draft_id = thread.draft_id.as_ref()?;
                    Some(self.bridge.request::<Value>(
                        "fluxmail:draft:delete",
                        json!({ "accountId": thread.account_id, "draftId": draft_id }),
                    ))
                })
                .collect();
            async move {
                let deletes = deletes.context("This draft is no longer available.")?;
                try_join_all(deletes).await?;
                Ok(ModifyResult { undo_token: None })
            }
            .boxed_local()
        } else {
            let targets: Vec<ThreadTarget> = threads.iter().map(ThreadTarget::of).collect();
            let undoable = !matches!(kind.as_str(), "delete" | "discardDraft");
            let request = self.bridge.request::<ModifyResult>(
                "fluxmail:mail:modify",
                json!({ "targets": targets, "action": action, "undoable": undoable }),
            );
            request.boxed_local()
        };
        log::debug!("{kind} on {count} conversations");
        let previous = removes.then(|| (self.threads.clone(), self.checked.clone()));
        for thread in self
            .threads
            .iter_mut()
            .filter(|thread| keys.contains(&thread.key()))
        {
            match kind.as_str() {
                "markRead" | "markUnread" => thread.unread = kind == "markUnread",
                "star" | "unstar" => thread.starred = kind == "star",
                "addLabels" | "removeLabels" => {
                    for label in action["labels"].as_array().into_iter().flatten() {
                        let Some(label) = label.as_str() else {
                            continue;
                        };
                        thread.labels.retain(|existing| existing != label);
                        if kind == "addLabels" {
                            thread.labels.push(label.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
        if removes {
            // A list that was loading would bring the rows back.
            self.list_generation += 1;
            self.threads.retain(|thread| !keys.contains(&thread.key()));
            self.checked.retain(|key| !keys.contains(key));
            if open.is_some() {
                match next
                    .as_ref()
                    .and_then(|next| self.threads.iter().position(|thread| &thread.key() == next))
                {
                    Some(index) => self.select_index(index, cx),
                    None => self.close_thread(cx),
                }
            }
        }
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                let same_list = this.list_context == context;
                match result {
                    Ok(result) => {
                        if let Some(token) = result.undo_token {
                            this.show_toast(action_success_message(&kind, count), Some(token), cx);
                        }
                        if same_list {
                            this.checked.retain(|key| !keys.contains(key));
                            if open.is_some()
                                && this.selected == open
                                && closes_open_thread(view, &kind)
                            {
                                this.close_thread(cx);
                            }
                        }
                    }
                    Err(error) => {
                        if let Some((threads, checked)) = previous.filter(|_| same_list) {
                            this.threads = threads;
                            this.checked = checked;
                            let reopen = open
                                .as_ref()
                                .filter(|_| this.selected.is_none() || this.selected == next);
                            if let Some(index) = reopen.and_then(|open| {
                                this.threads.iter().position(|thread| &thread.key() == open)
                            }) {
                                this.select_index(index, cx);
                            }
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
    }

    /// Marks a conversation read once it has opened, as the Electron app does: no toast and no
    /// Undo, and the list reloads only if it fails.
    pub(super) fn mark_opened_read(&mut self, target: ThreadTarget, cx: &mut Context<Self>) {
        let request = self.bridge.request::<ModifyResult>(
            "fluxmail:mail:modify",
            json!({ "targets": [target], "action": { "type": "markRead" }, "undoable": false }),
        );
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                this.update(cx, |this, cx| {
                    this.show_toast(error.to_string(), None, cx);
                    this.reload_threads(cx);
                })
                .ok();
            }
        })
        .detach();
    }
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
        assert_eq!(
            delete_action("drafts", false).unwrap()["type"],
            "discardDraft"
        );
        assert_eq!(
            delete_action("scheduled", false).unwrap()["type"],
            "discardDraft"
        );
        assert!(delete_action("trash", false).is_none());
        assert_eq!(delete_action("trash", true).unwrap()["type"], "delete");
        assert_eq!(delete_action("starred", false).unwrap()["type"], "trash");
        assert_eq!(delete_action("starred", true).unwrap()["type"], "trash");
        assert_eq!(delete_label("trash"), "Delete permanently");
        assert_eq!(
            permanent_delete_prompt(1),
            "Delete this conversation permanently? This cannot be undone."
        );
        assert_eq!(
            permanent_delete_prompt(3),
            "Delete 3 conversations permanently? This cannot be undone."
        );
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
    fn opens_the_next_row_as_electron_does() {
        let ids = ["a", "b", "c"];
        assert_eq!(next_after(&ids, 0).as_deref(), Some("b"));
        assert_eq!(next_after(&ids, 2).as_deref(), Some("b"));
        assert_eq!(next_after(&["a"], 0), None);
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
