//! Reply, Reply all and Forward under the open conversation, like the Electron reading pane's
//! quick reply. The sidecar works out each one's subject and whether it names its recipients.
//! A reply keeps no draft, so leaving one with anything written in it asks first.

use crate::model::ThreadSummary;
use gpui::{AppContext as _, Context, Entity, Subscription, Window};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    MailWindow,
    compose::{Composer, ComposerEvent, Delivery, ReplyKind, ReplySeed, Seed, release_attachments},
    composer_motion::Closing,
    draft::Then,
};

pub(super) struct OpenReply {
    pub kind: ReplyKind,
    pub composer: Entity<Composer>,
    /// Whether it rises out of the Reply and Forward buttons, which it does unless it took the
    /// place of another reply.
    pub rises: bool,
    _events: Subscription,
}

/// How a reply starts.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReplyStart {
    subject: String,
    names_recipients: bool,
    to: String,
    cc: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReplyOptions {
    offer_reply_all: bool,
    reply: ReplyStart,
    reply_all: ReplyStart,
    forward_subject: String,
}

/// What the open conversation's replies answer.
pub(super) struct ReplyContext {
    thread_id: String,
    account_id: String,
    message: Value,
    options: ReplyOptions,
}

impl ReplyContext {
    pub fn offers_reply_all(&self) -> bool {
        self.options.offer_reply_all
    }
}

/// The message a reply answers: the conversation's newest that isn't a draft.
fn reply_target(thread: &Value) -> Option<&Value> {
    thread["messages"]
        .as_array()?
        .iter()
        .rev()
        .find(|message| message["flags"]["draft"] != true)
}

impl MailWindow {
    /// Whether a reply can open under `row`'s conversation now: it is the open conversation and
    /// its reply options have loaded.
    pub(super) fn reply_ready_for(&self, row: &ThreadSummary) -> bool {
        self.reply_context.as_ref().is_some_and(|context| {
            context.thread_id == row.id && context.account_id == row.account_id
        }) && self
            .open_target()
            .is_some_and(|thread| thread.key() == row.key())
    }

    /// Asks the sidecar how Reply, Reply all and Forward start for the loaded conversation.
    pub(super) fn load_reply_options(&mut self, generation: u64, cx: &mut Context<Self>) {
        self.reply_context = None;
        let Some(thread) = &self.open_thread else {
            return;
        };
        let Some(message) = reply_target(thread) else {
            return;
        };
        let (Some(thread_id), Some(account_id)) =
            (thread["id"].as_str(), thread["accountId"].as_str())
        else {
            return;
        };
        let (thread_id, account_id, message) = (
            thread_id.to_string(),
            account_id.to_string(),
            message.clone(),
        );
        let request = self.bridge.request::<ReplyOptions>(
            "fluxmail:native:reply:options",
            json!({ "accountEmail": thread["accountEmail"], "message": message }),
        );
        cx.spawn(async move |this, cx| {
            let options = request.await;
            this.update(cx, |this, cx| {
                if generation != this.thread_generation {
                    return;
                }
                match options {
                    Ok(options) => {
                        // A reply the row menu asked for opens once its conversation can take it.
                        let pending = this
                            .pending_reply
                            .take_if(|(target, _)| {
                                target.thread_id == thread_id && target.account_id == account_id
                            })
                            .map(|(_, kind)| kind);
                        this.reply_context = Some(ReplyContext {
                            thread_id,
                            account_id,
                            message,
                            options,
                        });
                        if let Some(kind) = pending {
                            let (handle, entity) = (this.window, cx.entity());
                            cx.defer(move |cx| {
                                handle
                                    .update(cx, |_, window, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.open_reply(kind, window, cx)
                                        })
                                    })
                                    .ok();
                            });
                        }
                        cx.notify();
                    }
                    Err(error) => log::warn!("the reply options didn't load: {error:#}"),
                }
            })
            .ok();
        })
        .detach();
    }

    /// Opens a reply or forward under the conversation. Reply all from a message with no one
    /// else to reach opens a plain reply. A draft in the pane, or the same kind already open,
    /// leaves things as they are, and replacing a reply with something written in it asks first.
    pub(super) fn open_reply(
        &mut self,
        kind: ReplyKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.draft.is_some() {
            return;
        }
        let Some(context) = &self.reply_context else {
            return;
        };
        let kind = if kind == ReplyKind::ReplyAll && !context.options.offer_reply_all {
            ReplyKind::Reply
        } else {
            kind
        };
        if let Some(reply) = &self.reply {
            if reply.kind == kind {
                return;
            }
            if reply.composer.read(cx).is_dirty(cx) {
                return self.confirm_discard_reply(window, cx, move |this, window, cx| {
                    this.open_reply(kind, window, cx)
                });
            }
        }
        let start = match kind {
            ReplyKind::Reply => context.options.reply.clone(),
            ReplyKind::ReplyAll => context.options.reply_all.clone(),
            ReplyKind::Forward => ReplyStart {
                subject: context.options.forward_subject.clone(),
                names_recipients: false,
                to: String::new(),
                cc: String::new(),
            },
        };
        let Some(message_id) = context.message["id"].as_str() else {
            return;
        };
        let seed = ReplySeed {
            kind,
            thread_id: context.thread_id.clone(),
            message_id: message_id.to_string(),
            names_recipients: start.names_recipients,
            to: start.to,
            cc: start.cc,
            subject: start.subject,
            attachments: Vec::new(),
            message: context.message.clone(),
        };
        let attachments = context.message["attachments"]
            .as_array()
            .filter(|attachments| !attachments.is_empty());
        let (Some(attachments), ReplyKind::Forward) = (attachments, kind) else {
            return self.show_reply(seed, window, cx);
        };
        // A forward carries the message's files, downloaded first as in the Electron app. The
        // reply it replaces goes meanwhile. One that doesn't wait takes the other's place at once.
        self.reply = None;
        let prepare = self.bridge.request::<Vec<Value>>(
            "fluxmail:attachment:prepare",
            json!({
                "accountId": context.account_id,
                "messageId": message_id,
                "attachments": attachments,
            }),
        );
        let generation = self.thread_generation;
        cx.spawn_in(window, async move |this, cx| {
            let prepared = prepare.await;
            this.update_in(cx, |this, window, cx| {
                let mut seed = seed;
                match prepared {
                    Ok(attachments) => seed.attachments = attachments,
                    Err(_) => this.show_toast(
                        "Could not add the original attachments. You can still forward without them."
                            .to_string(),
                        None,
                        cx,
                    ),
                }
                if generation != this.thread_generation || this.reply.is_some() {
                    // No composer will hold these tokens.
                    release_attachments(&this.bridge, &seed.attachments);
                    return;
                }
                this.show_reply(seed, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn show_reply(&mut self, seed: ReplySeed, window: &mut Window, cx: &mut Context<Self>) {
        let Some(context) = &self.reply_context else {
            return;
        };
        let delay = self
            .bootstrap
            .as_ref()
            .map_or(0, |bootstrap| bootstrap.preferences.undo_send_delay_seconds);
        let (bridge, theme, account_id) =
            (self.bridge.clone(), self.theme, context.account_id.clone());
        let kind = seed.kind;
        // A reply sends from its conversation's account. One goes out by default from the address
        // the message was sent to, and a forward from the primary address.
        let accounts: Vec<_> = self
            .bootstrap
            .iter()
            .flat_map(|bootstrap| &bootstrap.accounts)
            .filter(|account| account.id == account_id)
            .cloned()
            .collect();
        let reply_to = (kind != ReplyKind::Forward).then_some(&context.message);
        let images = self.image_policy();
        let known_senders = self.known_senders.clone();
        let composer = cx.new(|cx| {
            let mut composer = Composer::new(
                bridge,
                theme,
                account_id,
                delay,
                Seed::Reply(seed),
                window,
                cx,
            );
            composer.set_image_policy(images);
            composer.load_senders(accounts, reply_to, &known_senders, cx);
            composer
        });
        let events = cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            this.reply_event(event, window, cx)
        });
        log::debug!("{kind:?} opened");
        self.menu = None;
        let rises = self.reply.is_none();
        self.closing_reply = None;
        self.reply = Some(OpenReply {
            kind,
            composer,
            rises,
            _events: events,
        });
        cx.notify();
    }

    fn reply_event(&mut self, event: &ComposerEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reply) = &self.reply else {
            return;
        };
        let kind = reply.kind;
        match event {
            ComposerEvent::Mailto(mailto) => return self.open_mailto(mailto.clone(), window, cx),
            ComposerEvent::Error(message) => return self.show_toast(message.clone(), None, cx),
            ComposerEvent::Closed => log::debug!("{kind:?} closed"),
            ComposerEvent::Delivered(delivery) => {
                self.show_delivered(delivery, cx);
                self.load_bootstrap(false, cx);
                self.reload_threads(cx);
                // A reply sent now shows in the conversation once it loads again. A forward can
                // start another conversation, and a delayed reply shows once the list's reload
                // says it waits out its undo delay.
                if kind != ReplyKind::Forward
                    && matches!(delivery, Delivery::Sent)
                    && let Some(index) = self.selected_index()
                {
                    if let Some(reply) = self.reply.take() {
                        self.keep_closing(reply.composer, Closing::Reply, cx);
                    }
                    self.select_index(index, cx);
                }
            }
        }
        if let Some(reply) = self.reply.take() {
            self.keep_closing(reply.composer, Closing::Reply, cx);
        }
        // A send undone while the reply was open opens as a draft now.
        self.reopen_undone_draft(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Drops the open reply before the reading pane moves on, asking first when something is
    /// written in it. Returns true when the move waits for the answer.
    pub(super) fn defer_to_reply(&mut self, then: Then, cx: &mut Context<Self>) -> bool {
        let Some(reply) = &self.reply else {
            return false;
        };
        if !reply.composer.read(cx).is_dirty(cx) {
            self.reply = None;
            return false;
        }
        // The prompt needs the window, which may be busy with the event that got here.
        let window = self.window;
        cx.spawn(async move |this, cx| {
            cx.update_window(window, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.confirm_discard_reply(window, cx, move |this, _, cx| then(this, cx))
                })
            })
            .ok();
        })
        .detach();
        true
    }

    /// Asks "Discard this unsent message?" as the Electron app does, and runs `then` after
    /// dropping the reply if the user agrees.
    fn confirm_discard_reply(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let answer = self.ask(
            "Discard this unsent message?",
            &["Discard", "Cancel"],
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Some(0) {
                // Keeping the reply also keeps the app open if it was quitting.
                cx.update(|_, cx| crate::termination::stay(cx)).ok();
                return;
            }
            this.update_in(cx, |this, window, cx| {
                this.reply = None;
                then(this, window, cx);
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_the_newest_message_that_isnt_a_draft() {
        let thread = json!({
            "messages": [
                { "id": "m1", "flags": { "draft": false } },
                { "id": "m2", "flags": { "draft": false } },
                { "id": "d1", "flags": { "draft": true } },
            ]
        });
        assert_eq!(reply_target(&thread).unwrap()["id"], "m2");
        assert!(reply_target(&json!({ "messages": [] })).is_none());
    }

    #[test]
    fn reads_the_reply_options() {
        let start = json!({ "subject": "Re: Hi", "namesRecipients": false, "to": "", "cc": "" });
        let options: ReplyOptions = serde_json::from_value(json!({
            "offerReplyAll": true,
            "reply": start,
            "replyAll": start,
            "forwardSubject": "Fwd: Hi",
        }))
        .unwrap();
        assert!(options.offer_reply_all);
        assert_eq!(options.forward_subject, "Fwd: Hi");
    }
}
