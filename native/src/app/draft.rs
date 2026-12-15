//! A conversation's saved draft, edited in the reading pane under the conversation as in the
//! Electron app. The reader leaves drafts out, and the draft saves before the reading pane moves
//! to another conversation. A save that fails keeps the pane where it is.

use std::{cell::RefCell, rc::Rc};

use gpui::{AppContext as _, Context, Entity, Subscription, Window};
use serde_json::{Value, json};

use super::{
    MailWindow,
    compose::{Composer, ComposerEvent, DraftSeed, Seed, release_attachments},
};
use crate::model::ThreadSummary;

pub(super) struct OpenDraft {
    pub thread_id: String,
    pub composer: Entity<Composer>,
    /// False when the draft is all the conversation has, so it fills the reading pane.
    pub beside_messages: bool,
    _events: Subscription,
}

/// What the reading pane does once the open draft has saved or the unsent reply is dropped,
/// such as opening another conversation or running an action on this one.
pub(super) type Then = Box<dyn FnOnce(&mut MailWindow, &mut Context<MailWindow>)>;

/// The conversation as the reader shows it: without drafts, except `keep_drafts`, messages
/// waiting out their undo delay.
pub(super) fn without_drafts(thread: &Value, keep_drafts: &[&str]) -> Value {
    let mut thread = thread.clone();
    if let Some(messages) = thread["messages"].as_array_mut() {
        messages.retain(|message| {
            message["flags"]["draft"] != true
                || message["draftId"]
                    .as_str()
                    .is_some_and(|id| keep_drafts.contains(&id))
        });
    }
    thread
}

/// The ids of the messages the reader shows, as [`without_drafts`] leaves them.
pub(super) fn shown_message_ids(thread: &Value, keep_drafts: &[&str]) -> Vec<Value> {
    without_drafts(thread, keep_drafts)["messages"]
        .as_array()
        .map(|messages| {
            messages
                .iter()
                .map(|message| message["id"].clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The conversation's newest saved draft. In the Scheduled view a row names its draft, and only
/// that one counts.
fn saved_draft<'a>(thread: &'a Value, draft_id: Option<&str>) -> Option<&'a Value> {
    thread["messages"].as_array()?.iter().rev().find(|message| {
        message["flags"]["draft"] == true
            && message["draftId"]
                .as_str()
                .is_some_and(|id| draft_id.is_none_or(|wanted| wanted == id))
    })
}

/// The draft of `row`'s message waiting out its undo delay, which the reader shows as a message
/// rather than a draft.
pub(super) fn pending_send(row: &ThreadSummary) -> Option<&str> {
    row.pending_send
        .then_some(row.draft_id.as_deref())
        .flatten()
}

impl MailWindow {
    /// The drafts of messages waiting out their undo delay, which the reader shows as messages:
    /// those sent from this window, and the one the open conversation's row names, as
    /// [`pending_send`] finds it.
    pub(super) fn pending_send_drafts(&self) -> Vec<&str> {
        let row = self.selected.as_deref().and_then(|selected| {
            self.threads
                .iter()
                .find(|thread| thread.key() == selected)
                .and_then(pending_send)
        });
        self.pending_sends
            .iter()
            .map(|(_, draft_id)| draft_id.as_str())
            .chain(row)
            .collect()
    }

    /// Stops waiting to open an undone send's draft, as when the reading pane moves on.
    pub(super) fn forget_undone_draft(&mut self) {
        self.reopen_draft = None;
        self.reopen_started = None;
    }

    /// Opens the draft of a send that was undone, as the Electron reading pane does once the
    /// conversation is no longer waiting on it. It waits while a reply or another draft is open
    /// under the conversation, and until the conversation has loaded with the draft in it.
    pub(super) fn reopen_undone_draft(&mut self, cx: &mut Context<Self>) {
        let Some(draft_id) = self.reopen_draft.clone() else {
            return;
        };
        // Opening it again in the same load would only repeat the requests in flight.
        if self.reply.is_some()
            || self.draft.is_some()
            || self.reopen_started == Some(self.thread_generation)
            || self.pending_send_drafts().contains(&draft_id.as_str())
        {
            return;
        }
        let (Some(summary), Some(thread)) = (&self.open_summary, &self.open_thread) else {
            return;
        };
        if saved_draft(thread, Some(&draft_id)).is_none() {
            return;
        }
        let mut summary = summary.clone();
        // The row may still say the message waits, until the list loads again.
        summary.pending_send = false;
        summary.draft_id = Some(draft_id);
        // `reopen_draft` stays until the draft shows, since a newer load drops this one.
        self.reopen_started = Some(self.thread_generation);
        self.load_draft(summary, self.thread_generation, cx);
    }

    /// Checks before the reading pane leaves the open conversation, as the Electron app's
    /// `prepareReadingNavigation` does: an open draft saves first, and an unsent reply with
    /// something written in it asks first. Returns true when `then` waits for that, and false
    /// when the caller can go ahead now. A failed save or a Cancel drops `then`.
    pub(super) fn wait_to_leave(
        &mut self,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(draft) = &self.draft {
            let composer = draft.composer.clone();
            self.after_draft = Some(Box::new(then));
            composer.update(cx, |composer, cx| composer.finish(cx));
            return true;
        }
        self.defer_to_reply(Box::new(then), cx)
    }

    /// Saves the new message and the reading pane's draft, and asks before dropping an unsent
    /// reply, then runs `then`, as the Electron app does before its window closes. A failed save
    /// or a kept reply leaves everything open and `then` unrun.
    pub(super) fn save_before_leaving(&mut self, then: Then, cx: &mut Context<Self>) {
        if let Some((composer, _)) = &self.composer {
            let composer = composer.clone();
            self.after_composer =
                Some(Box::new(move |this, cx| this.save_before_leaving(then, cx)));
            composer.update(cx, |composer, cx| composer.finish(cx));
            return;
        }
        let then = Rc::new(RefCell::new(Some(then)));
        let later = then.clone();
        let waits = self.wait_to_leave(
            move |this, cx| {
                if let Some(then) = later.borrow_mut().take() {
                    this.save_before_leaving(then, cx);
                }
            },
            cx,
        );
        if !waits && let Some(then) = then.borrow_mut().take() {
            then(self, cx);
        }
    }

    /// Quit, from the menu, `cmd-q` or the Dock: saves the drafts first, as quitting the Electron
    /// app does, and quits unless the user keeps an unsent reply.
    pub fn quit_after_saving(&mut self, cx: &mut Context<Self>) {
        self.save_before_leaving(
            Box::new(|_, cx| {
                log::debug!("quitting");
                crate::termination::leave(cx)
            }),
            cx,
        )
    }

    /// Whether the window may close now. If not, it saves first and quits afterwards, since
    /// closing the window ends the app.
    pub(super) fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let nothing_open = self.composer.is_none() && self.draft.is_none() && self.reply.is_none();
        if self.leaving || nothing_open {
            return true;
        }
        log::debug!("the window waits for its drafts before closing");
        self.save_before_leaving(
            Box::new(|this, cx| {
                log::debug!("the window closes");
                this.leaving = true;
                crate::termination::leave(cx);
            }),
            cx,
        );
        false
    }

    /// Opens the row with this `ThreadSummary::key` if it is still in the list, and closes the
    /// open conversation otherwise.
    pub(super) fn open_row_by_key(&mut self, key: &str, cx: &mut Context<Self>) {
        match self.threads.iter().position(|thread| thread.key() == key) {
            Some(index) => self.select_index(index, cx),
            None => self.close_thread(cx),
        }
    }

    /// Opens the loaded conversation's saved draft under it, after preparing its attachments and
    /// reading its recipient fields as typed, as the Electron reading pane does.
    pub(super) fn load_draft(
        &mut self,
        summary: ThreadSummary,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        if self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.thread_id == summary.id)
        {
            return;
        }
        let Some(thread) = &self.open_thread else {
            return;
        };
        let Some(draft) = saved_draft(thread, summary.draft_id.as_deref()) else {
            // The row said there was a draft, but it has since gone.
            if summary.draft
                && let Some(row) = self
                    .threads
                    .iter_mut()
                    .find(|row| row.key() == summary.key())
            {
                row.draft = false;
                cx.notify();
            }
            return;
        };
        let (Some(draft_id), Some(message_id)) = (draft["draftId"].as_str(), draft["id"].as_str())
        else {
            return;
        };
        if summary.pending_send || self.finished_draft.as_deref() == Some(draft_id) {
            return;
        }
        let window = self.window;
        let account_id = summary.account_id.clone();
        let prepare = draft["attachments"]
            .as_array()
            .filter(|attachments| !attachments.is_empty())
            .map(|attachments| {
                self.bridge.request::<Vec<Value>>(
                    "fluxmail:attachment:prepare",
                    json!({
                        "accountId": account_id,
                        "messageId": message_id,
                        "attachments": attachments,
                    }),
                )
            });
        let recipient_fields = self.bridge.request::<Value>(
            "fluxmail:draft:recipient-fields",
            json!({ "accountId": account_id, "draftId": draft_id }),
        );
        let beside_messages = thread["messages"].as_array().is_some_and(|messages| {
            messages
                .iter()
                .any(|message| message["flags"]["draft"] != true)
        });
        let seed = DraftSeed {
            draft_id: draft_id.to_string(),
            from: draft["from"]["email"].as_str().map(str::to_string),
            subject: draft["subject"].as_str().unwrap_or_default().to_string(),
            open: json!({
                "draft": draft,
                "messages": thread["messages"],
                "accountEmail": thread["accountEmail"],
            }),
        };
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let attachments = match prepare {
                Some(prepare) => prepare.await,
                None => Ok(Vec::new()),
            };
            let recipient_fields = recipient_fields.await;
            let (attachments, recipient_fields) = match (attachments, recipient_fields) {
                (Ok(attachments), Ok(fields)) => (attachments, fields),
                (attachments, fields) => {
                    if let Ok(attachments) = &attachments {
                        release_attachments(&bridge, attachments);
                    }
                    let error = attachments
                        .err()
                        .or(fields.err())
                        .map(|error| error.to_string());
                    this.update(cx, |this, cx| {
                        if generation == this.thread_generation
                            && let Some(error) = error
                        {
                            this.show_toast(error, None, cx);
                        }
                    })
                    .ok();
                    return;
                }
            };
            let mut seed = seed;
            seed.open["attachments"] = json!(attachments);
            seed.open["recipientFields"] = recipient_fields;
            let shown = cx.update_window(window, |_, window, cx| {
                this.update(cx, |this, cx| {
                    // A reply opened meanwhile keeps the pane, as `open_reply` keeps a draft. An
                    // undone send's draft that this load was opening tries again once it closes.
                    if generation != this.thread_generation
                        || this.draft.is_some()
                        || this.reply.is_some()
                    {
                        if this.reopen_started == Some(generation) {
                            this.reopen_started = None;
                        }
                        return false;
                    }
                    this.show_draft(summary.id, account_id, beside_messages, seed, window, cx);
                    true
                })
                .unwrap_or(false)
            });
            if !matches!(shown, Ok(true)) {
                release_attachments(&bridge, &attachments);
            }
        })
        .detach();
    }

    fn show_draft(
        &mut self,
        thread_id: String,
        account_id: String,
        beside_messages: bool,
        seed: DraftSeed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delay = self
            .bootstrap
            .as_ref()
            .map_or(0, |bootstrap| bootstrap.preferences.undo_send_delay_seconds);
        let bridge = self.bridge.clone();
        let theme = self.theme;
        let accounts = self
            .bootstrap
            .as_ref()
            .map(|bootstrap| bootstrap.accounts.clone())
            .unwrap_or_default();
        let images = self.image_policy();
        let known_senders = self.known_senders.clone();
        let composer = cx.new(|cx| {
            let mut composer = Composer::new(
                bridge,
                theme,
                account_id,
                delay,
                Seed::Draft(seed),
                window,
                cx,
            );
            composer.set_image_policy(images);
            composer.load_senders(accounts, None, &known_senders, cx);
            composer
        });
        let events = cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            this.draft_event(event, window, cx)
        });
        log::debug!("draft opened in the reading pane");
        self.draft = Some(OpenDraft {
            thread_id,
            composer,
            beside_messages,
            _events: events,
        });
        // The pane holds one draft, so an undone send waiting to open has opened, or can't.
        self.forget_undone_draft();
        cx.notify();
    }

    fn draft_event(&mut self, event: &ComposerEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        let beside_messages = draft.beside_messages;
        match event {
            ComposerEvent::Mailto(mailto) => return self.open_mailto(mailto.clone(), window, cx),
            ComposerEvent::Error(message) => {
                // A failed save keeps the reading pane on the draft, and the app open.
                self.after_draft = None;
                crate::termination::stay(cx);
                self.show_toast(message.clone(), None, cx);
                return;
            }
            ComposerEvent::Closed => log::debug!("draft closed"),
            ComposerEvent::Delivered(delivery) => {
                self.finished_draft = draft.composer.read(cx).draft_id().map(str::to_string);
                self.show_delivered(delivery, cx);
            }
        }
        let delivered = matches!(event, ComposerEvent::Delivered(_));
        self.draft = None;
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        self.load_bootstrap(false, cx);
        self.reload_threads(cx);
        match self.after_draft.take() {
            Some(then) => then(self, cx),
            // A sent draft shows as a message once the conversation loads again.
            None if delivered => {
                if let Some(index) = self.selected_index() {
                    self.select_index(index, cx);
                }
            }
            // A discarded draft leaves the conversation's messages, or nothing.
            None if !beside_messages => self.close_thread(cx),
            None => cx.notify(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread() -> Value {
        json!({
            "messages": [
                { "id": "m1", "flags": { "draft": false } },
                { "id": "d1", "draftId": "a", "flags": { "draft": true } },
                { "id": "d2", "draftId": "b", "flags": { "draft": true } },
            ]
        })
    }

    #[test]
    fn leaves_drafts_out_of_the_reader() {
        let ids = |thread: Value| -> Vec<String> {
            thread["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|message| message["id"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(ids(without_drafts(&thread(), &[])), ["m1"]);
        assert_eq!(ids(without_drafts(&thread(), &["b"])), ["m1", "d2"]);
        assert_eq!(
            ids(without_drafts(&thread(), &["a", "b"])),
            ["m1", "d1", "d2"]
        );
    }

    #[test]
    fn shows_a_reply_waiting_out_its_undo_delay() {
        // Without the reply counted, sending it changed nothing the reader would draw again,
        // so it showed only once the delay ended and the sent copy arrived.
        let before = json!({ "messages": [{ "id": "m1", "flags": { "draft": false } }] });
        let pending = thread();
        assert_ne!(
            shown_message_ids(&before, &[]),
            shown_message_ids(&pending, &["b"])
        );
        assert_eq!(
            shown_message_ids(&pending, &["b"]),
            [json!("m1"), json!("d2")]
        );
        // Taken back, it is a draft again and leaves the reader.
        assert_eq!(shown_message_ids(&pending, &[]), [json!("m1")]);
    }

    #[test]
    fn names_the_pending_send_only_while_the_row_waits() {
        let row = |pending_send: bool, draft_id: Option<&str>| -> ThreadSummary {
            serde_json::from_value(json!({
                "id": "t1", "accountId": "a", "subject": "", "senderName": "", "snippet": "",
                "date": "", "unread": false, "starred": false, "draft": true,
                "hasAttachments": false, "messageCount": 2, "labels": [],
                "draftId": draft_id, "pendingSend": pending_send,
            }))
            .unwrap()
        };
        assert_eq!(pending_send(&row(true, Some("b"))), Some("b"));
        assert_eq!(pending_send(&row(false, Some("b"))), None);
        assert_eq!(pending_send(&row(true, None)), None);
    }

    #[test]
    fn finds_the_newest_or_the_named_draft() {
        let thread = thread();
        assert_eq!(saved_draft(&thread, None).unwrap()["id"], "d2");
        assert_eq!(saved_draft(&thread, Some("a")).unwrap()["id"], "d1");
        assert!(saved_draft(&thread, Some("c")).is_none());
    }
}
