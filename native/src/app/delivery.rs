//! The notices for sent messages, stacked above the latest toast as the Electron app's delivery
//! notices are. Each keeps its own Undo until its message goes, so a second send doesn't take
//! the first one's away.

use std::time::Duration;

use std::rc::Rc;

use gpui::{ClickEvent, Context, SharedString, Task};
use serde_json::{Value, json};

use super::{
    MailWindow, TOAST_DURATION,
    compose::Delivery,
    toasts::{Handler, ToastEntry},
};

/// How long after its undo delay a sent message still shows in its conversation as it waits:
/// time for the mail service to send it and for its sent copy to replace it.
const SENDING_GRACE: Duration = Duration::from_secs(60);

pub(super) struct DeliveryNotice {
    /// The schedule's ID while it can be canceled, and a number of its own for a sent message.
    id: SharedString,
    text: SharedString,
    /// The schedule that the notice's button cancels, until the message goes.
    schedule_id: Option<String>,
    /// "Undo" for a message in its undo delay, and "Cancel" for one scheduled for later.
    action: &'static str,
    _dismiss: Task<()>,
}

impl MailWindow {
    /// Says the message was sent, with Undo while it waits out the undo delay.
    pub(super) fn show_delivered(&mut self, delivery: &Delivery, cx: &mut Context<Self>) {
        match delivery {
            Delivery::Sent => {
                self.delivery_sequence += 1;
                let id = format!("sent-{}", self.delivery_sequence);
                self.show_delivery(id, "Message sent.", None, TOAST_DURATION, cx);
            }
            Delivery::Undo {
                schedule_id,
                send_at,
                draft_id,
            } => {
                let until = chrono::DateTime::parse_from_rfc3339(send_at)
                    .ok()
                    .and_then(|send_at| {
                        (send_at.with_timezone(&chrono::Utc) - chrono::Utc::now())
                            .to_std()
                            .ok()
                    })
                    .unwrap_or_default();
                let id = schedule_id.clone();
                let undo = Some((schedule_id.clone(), "Undo"));
                self.show_delivery(id, "Message sent.", undo, until, cx);
                // The conversation shows the message while it waits, even when a later send
                // in the same conversation is the one its row names. It stays shown for a while
                // after its delay, while the mail service sends it and its sent copy arrives.
                if let Some(draft_id) = draft_id {
                    self.pending_sends
                        .push((schedule_id.clone(), draft_id.clone()));
                    let schedule_id = schedule_id.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(until + SENDING_GRACE).await;
                        this.update(cx, |this, cx| {
                            this.pending_sends.retain(|(id, _)| *id != schedule_id);
                            // A send that failed leaves its draft, which shows as a draft again.
                            this.show_open_thread_if_changed();
                            cx.notify();
                        })
                        .ok();
                    })
                    .detach();
                }
            }
            Delivery::Scheduled {
                schedule_id,
                send_at,
            } => {
                let text = match chrono::DateTime::parse_from_rfc3339(send_at) {
                    Ok(send_at) => format!(
                        "Message scheduled for {}.",
                        send_at
                            .with_timezone(&chrono::Local)
                            .format("%b %-d, %Y, %-I:%M %p")
                    ),
                    Err(_) => "Message scheduled.".to_string(),
                };
                // The Scheduled mailbox's count changes.
                self.load_bootstrap(false, cx);
                let id = schedule_id.clone();
                let cancel = Some((schedule_id.clone(), "Cancel"));
                self.show_delivery(id, &text, cancel, TOAST_DURATION, cx);
            }
        }
    }

    /// Shows a sent message's notice for `duration`, in place of the one with the same `id`.
    /// With a schedule, the notice's button cancels it. A message in its undo delay goes when
    /// the notice does, and then the list reloads to show it in Sent, as the Electron app does.
    fn show_delivery(
        &mut self,
        id: String,
        text: &str,
        cancel: Option<(String, &'static str)>,
        duration: Duration,
        cx: &mut Context<Self>,
    ) {
        log::debug!("delivery {text:?}, undo {}", cancel.is_some());
        let id = SharedString::from(id);
        let (schedule_id, action) = cancel.map_or((None, ""), |(id, action)| (Some(id), action));
        let sending = action == "Undo";
        let dismiss = cx.spawn({
            let id = id.clone();
            async move |this, cx| {
                cx.background_executor().timer(duration).await;
                this.update(cx, |this, cx| {
                    this.deliveries.retain(|notice| notice.id != id);
                    if sending {
                        this.load_bootstrap(false, cx);
                        this.refresh_threads(cx);
                    }
                    cx.notify();
                })
                .ok();
            }
        });
        let notice = DeliveryNotice {
            id: id.clone(),
            text: text.to_string().into(),
            schedule_id,
            action,
            _dismiss: dismiss,
        };
        match self.deliveries.iter_mut().find(|notice| notice.id == id) {
            Some(existing) => *existing = notice,
            None => self.deliveries.push(notice),
        }
        cx.notify();
    }

    /// A notice of its own in the stack, which leaves the latest toast and its Undo in place.
    pub(super) fn show_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.delivery_sequence += 1;
        let id = format!("notice-{}", self.delivery_sequence);
        self.show_delivery(id, &text, None, TOAST_DURATION, cx);
    }

    fn dismiss_delivery(&mut self, id: &str, cx: &mut Context<Self>) {
        self.deliveries.retain(|notice| notice.id != id);
        cx.notify();
    }

    /// Cancels the message in its undo delay or scheduled for later, which leaves it in Drafts.
    /// Without an `id`, as in a demo step, it cancels the latest one that can be.
    pub(super) fn undo_send(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let Some(notice) = self
            .deliveries
            .iter_mut()
            .rev()
            .filter(|notice| id.is_none_or(|id| notice.id == id))
            .find(|notice| notice.schedule_id.is_some())
        else {
            return;
        };
        let (id, schedule_id) = (notice.id.clone(), notice.schedule_id.take());
        let undoing = notice.action == "Undo";
        let request = self.bridge.request::<Value>(
            "fluxmail:draft:cancel-scheduled",
            json!({ "scheduleId": schedule_id }),
        );
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| match result {
                Ok(result) => {
                    // The draft can open in the reading pane again, and does at once when its
                    // conversation is open, as in the Electron app.
                    this.finished_draft = None;
                    if let Some(schedule_id) = &schedule_id {
                        this.pending_sends.retain(|(id, _)| id != schedule_id);
                    }
                    if undoing {
                        this.reopen_draft = result["draftId"].as_str().map(str::to_string);
                        this.reopen_started = None;
                        this.show_open_thread_if_changed();
                        this.reopen_undone_draft(cx);
                    }
                    this.show_delivery(
                        id.to_string(),
                        "Sending canceled. The message is in Drafts.",
                        None,
                        TOAST_DURATION,
                        cx,
                    );
                    this.load_bootstrap(false, cx);
                    this.reload_threads(cx);
                }
                Err(error) => {
                    this.dismiss_delivery(&id, cx);
                    this.show_toast(error.to_string(), None, cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Undo on the nth notice, for a demo step, or on the latest that has one.
    pub(super) fn demo_undo_send(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let id = index
            .and_then(|index| self.deliveries.get(index))
            .map(|notice| notice.id.clone());
        self.undo_send(id.as_deref(), cx);
    }

    pub(super) fn dump_deliveries(&self) {
        for notice in &self.deliveries {
            log::info!(
                "notice {}: {:?}, undo {}",
                notice.id,
                notice.text,
                notice.schedule_id.is_some()
            );
        }
    }

    /// The notices, oldest first, each with Undo or Cancel while it has one and a button that
    /// dismisses it.
    pub(super) fn delivery_toasts(&self, cx: &mut Context<Self>) -> Vec<ToastEntry> {
        self.deliveries
            .iter()
            .map(|notice| {
                let undo = notice.schedule_id.is_some().then(|| {
                    let id = notice.id.clone();
                    let undo: Handler = Rc::new(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.undo_send(Some(&id), cx)
                    }));
                    (notice.action, undo)
                });
                let id = notice.id.clone();
                ToastEntry {
                    key: format!("delivery-{}", notice.id).into(),
                    version: notice.text.clone(),
                    text: notice.text.clone(),
                    action: undo,
                    on_dismiss: Rc::new(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.dismiss_delivery(&id, cx)
                    })),
                }
            })
            .collect()
    }
}
