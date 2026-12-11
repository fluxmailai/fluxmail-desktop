//! The composer, like the Electron app's `ComposeDialog`: a new message over the mail window, or a
//! saved draft in the reading pane under its conversation. The fields are GPUI text fields and the
//! message is the TipTap editor in [`EditorView`]. Drafts save 1.5 seconds after a change, one
//! save at a time, and sending waits for the last save so the sent message replaces its draft.

use std::{sync::Arc, time::Duration};

use futures::{
    FutureExt as _, StreamExt as _,
    future::{LocalBoxFuture, Shared},
};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, Focusable as _,
    FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, actions, div,
    prelude::FluentBuilder as _, px, rgba, svg,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    bridge::Bridge,
    demo::Step,
    editor::{EditorKey, EditorMessage, EditorState, EditorView, OpenedDraft},
    text_field::{TextField, TextFieldEvent},
    theme::Theme,
};

actions!(composer, [SendMessage, CloseComposer]);

pub const KEY_CONTEXT: &str = "Composer";
const AUTOSAVE_DELAY: Duration = Duration::from_millis(1_500);

pub enum ComposerEvent {
    /// The composer closed, after saving or discarding its draft.
    Closed,
    /// The message was sent, or will be once the undo delay ends.
    Delivered(Delivery),
    Error(String),
}

pub enum Delivery {
    Sent,
    /// Sends at `send_at` unless the schedule is canceled first.
    Undo {
        schedule_id: String,
        send_at: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A new message over the mail window, which Escape closes.
    Dialog,
    /// A saved draft in the reading pane. It has no close button and ignores Escape, and it saves
    /// when the reading pane moves to another conversation.
    Draft,
    /// A reply or forward under the conversation, like the Electron app's quick reply. It keeps
    /// no draft, and Escape or Cancel drops it.
    Reply,
}

/// What a composer starts with.
pub enum Seed {
    New,
    Draft(DraftSeed),
    Reply(ReplySeed),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyKind {
    Reply,
    ReplyAll,
    Forward,
}

/// A reply or forward of one message, with the fields the Electron reading pane starts it with.
pub struct ReplySeed {
    pub kind: ReplyKind,
    pub thread_id: String,
    pub message_id: String,
    /// The reply lists its recipients because the message has an address the mail service
    /// won't take. Otherwise the sidecar works them out from the message.
    pub names_recipients: bool,
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// The forwarded message's attachment tokens.
    pub attachments: Vec<Value>,
}

/// What a reply was started with, to send it and to tell whether it changed.
#[derive(Clone)]
struct ReplyTarget {
    kind: ReplyKind,
    thread_id: String,
    message_id: String,
    names_recipients: bool,
    to: String,
    cc: String,
    subject: String,
    attachments_changed: bool,
}

impl ReplyTarget {
    /// Forwards and replies that name their recipients show the recipient fields.
    fn shows_fields(&self) -> bool {
        self.kind == ReplyKind::Forward || self.names_recipients
    }
}

/// A saved draft for the composer to open.
pub struct DraftSeed {
    pub draft_id: String,
    /// The address the draft is sent from.
    pub from: Option<String>,
    pub subject: String,
    /// The editor page's `openDraft` input, which works out the rest.
    pub open: Value,
}

/// A draft save, which later saves and sending wait for. It resolves to the draft's ID.
type Save = Shared<LocalBoxFuture<'static, Result<String, String>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    To,
    Cc,
    Bcc,
    Subject,
}

/// The composer's message, read when a save or send starts.
#[derive(Clone, Debug, Default)]
struct Fields {
    to: String,
    cc: String,
    bcc: String,
    subject: String,
    html: String,
    text: String,
    from: Option<String>,
    reply_to_message_id: Option<String>,
    /// Attachment tokens from the sidecar.
    attachments: Vec<Value>,
}

impl Fields {
    /// Whether there is anything to keep as a draft, as the Electron composer decides.
    fn has_content(&self) -> bool {
        [&self.text, &self.subject, &self.to, &self.cc, &self.bcc]
            .iter()
            .any(|value| !value.trim().is_empty())
            || !self.attachments.is_empty()
    }
}

/// One recipient field, read by the sidecar with the Electron composer's rules.
#[derive(Clone, Debug, Deserialize)]
struct ParsedField {
    addresses: Vec<Value>,
    invalid: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DraftResult {
    draft_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScheduledResult {
    schedule_id: String,
    send_at: String,
}

pub struct Composer {
    bridge: Arc<Bridge>,
    theme: Theme,
    mode: Mode,
    account_id: String,
    from: Option<String>,
    reply_to_message_id: Option<String>,
    /// Attachment tokens, released when the composer goes.
    attachments: Vec<Value>,
    /// The saved draft for the editor page to open once it loads.
    pending_draft: Option<Value>,
    reply: Option<ReplyTarget>,
    undo_send_delay: u32,
    to: Entity<TextField>,
    cc: Entity<TextField>,
    bcc: Entity<TextField>,
    subject: Entity<TextField>,
    show_cc: bool,
    show_bcc: bool,
    /// The To, Cc and Bcc rows fold into one line while the message has focus.
    recipients_collapsed: bool,
    editor: Option<EditorView>,
    html: String,
    text: String,
    format: EditorState,
    /// The address field shown in place of the Electron app's `window.prompt` for a link.
    link: Option<Entity<TextField>>,
    draft_id: Option<String>,
    /// Counts changes, so a save knows whether the draft changed again while it ran.
    revision: u64,
    saved_revision: u64,
    save: Option<Save>,
    autosave: Task<()>,
    /// Set while sending, closing or discarding, which stops autosave.
    finishing: bool,
    sending: bool,
    _subscriptions: Vec<Subscription>,
    _editor_messages: Option<Task<()>>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    pub fn new(
        bridge: Arc<Bridge>,
        theme: Theme,
        account_id: String,
        undo_send_delay: u32,
        seed: Seed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = |placeholder: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| TextField::new(theme, cx).plain().placeholder(placeholder))
        };
        let to = field("name@example.com", cx);
        let cc = field("", cx);
        let bcc = field("", cx);
        let subject = field("", cx);
        match &seed {
            Seed::New => {}
            Seed::Draft(draft) => {
                subject.update(cx, |field, cx| field.set_text(&draft.subject, window, cx));
            }
            Seed::Reply(reply) => {
                for (field, text) in [
                    (&to, &reply.to),
                    (&cc, &reply.cc),
                    (&subject, &reply.subject),
                ] {
                    field.update(cx, |field, cx| field.set_text(text, window, cx));
                }
            }
        }
        let subscriptions = [
            (to.clone(), Field::To),
            (cc.clone(), Field::Cc),
            (bcc.clone(), Field::Bcc),
            (subject.clone(), Field::Subject),
        ]
        .into_iter()
        .map(|(entity, field)| {
            cx.subscribe_in(&entity, window, move |this, _, event, window, cx| {
                this.field_event(field, event, window, cx)
            })
        })
        .collect();
        let (editor, messages) = match EditorView::new(window, cx) {
            Ok((mut editor, messages)) => {
                editor.view.set_background(theme.paper, cx);
                editor.set_theme(&theme);
                (Some(editor), Some(messages))
            }
            Err(error) => {
                log::error!("{error:#}");
                (None, None)
            }
        };
        let editor_messages = messages.map(|mut messages| {
            cx.spawn_in(window, async move |this, cx| {
                while let Some(message) = messages.next().await {
                    let handled = this.update_in(cx, |this, window, cx| {
                        this.editor_message(message, window, cx)
                    });
                    if handled.is_err() {
                        break;
                    }
                }
            })
        });
        let mut composer = Self {
            bridge,
            theme,
            mode: Mode::Dialog,
            account_id,
            from: None,
            reply_to_message_id: None,
            attachments: Vec::new(),
            pending_draft: None,
            reply: None,
            undo_send_delay,
            to,
            cc,
            bcc,
            subject,
            show_cc: false,
            show_bcc: false,
            recipients_collapsed: false,
            editor,
            html: String::new(),
            text: String::new(),
            format: EditorState::default(),
            link: None,
            draft_id: None,
            revision: 0,
            saved_revision: 0,
            save: None,
            autosave: Task::ready(()),
            finishing: false,
            sending: false,
            _subscriptions: subscriptions,
            _editor_messages: editor_messages,
        };
        match seed {
            Seed::New => {
                let focus = composer.to.focus_handle(cx);
                window.focus(&focus, cx);
            }
            // A draft in the reading pane leaves focus where it is, so the list's shortcuts
            // keep working until the user clicks into the draft.
            Seed::Draft(draft) => {
                composer.mode = Mode::Draft;
                composer.draft_id = Some(draft.draft_id);
                composer.from = draft.from;
                // The draft's tokens, until the editor page says which of them to keep.
                composer.attachments = draft.open["attachments"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                composer.pending_draft = Some(draft.open);
            }
            Seed::Reply(reply) => {
                composer.mode = Mode::Reply;
                composer.attachments = reply.attachments;
                composer.show_cc = !reply.cc.is_empty();
                let target = ReplyTarget {
                    kind: reply.kind,
                    thread_id: reply.thread_id,
                    message_id: reply.message_id,
                    names_recipients: reply.names_recipients,
                    to: reply.to,
                    cc: reply.cc,
                    subject: reply.subject,
                    attachments_changed: false,
                };
                // As in the Electron app, the To field takes focus when it shows, and the
                // message does once the editor page loads otherwise.
                if target.shows_fields() {
                    let focus = composer.to.focus_handle(cx);
                    window.focus(&focus, cx);
                }
                composer.reply = Some(target);
            }
        }
        composer
    }

    /// Whether a reply has anything the user would lose by dropping it, as the Electron quick
    /// reply decides.
    pub fn is_dirty(&self, cx: &App) -> bool {
        let Some(reply) = &self.reply else {
            return false;
        };
        let fields = self.fields(cx);
        !fields.text.trim().is_empty()
            || reply.attachments_changed
            || (reply.shows_fields()
                && (fields.to.trim() != reply.to.trim()
                    || fields.cc.trim() != reply.cc.trim()
                    || !fields.bcc.trim().is_empty()
                    || fields.subject != reply.subject))
    }

    pub fn draft_id(&self) -> Option<&str> {
        self.draft_id.as_deref()
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        for field in [&self.to, &self.cc, &self.bcc, &self.subject]
            .into_iter()
            .chain(self.link.as_ref())
        {
            field.update(cx, |field, cx| field.set_theme(theme, cx));
        }
        if let Some(editor) = &mut self.editor {
            editor.view.set_background(theme.paper, cx);
            editor.set_theme(&theme);
        }
        cx.notify();
    }

    /// Sets a field's text as typing would, for demo steps.
    pub fn demo_set_field(
        &mut self,
        name: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = match name {
            "to" => &self.to,
            "cc" => {
                self.show_cc = true;
                &self.cc
            }
            "bcc" => {
                self.show_bcc = true;
                &self.bcc
            }
            "subject" => &self.subject,
            _ => {
                log::warn!("the demo has no compose field {name}");
                return;
            }
        };
        field.update(cx, |field, cx| field.set_text(text, window, cx));
        self.changed(cx);
    }

    /// Types into the message, for demo steps.
    pub fn demo_type(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
        if let Some(editor) = &mut self.editor {
            let text = json!(text);
            editor.run(format!("window.fluxmailEditor.insertText({text});"));
        }
    }

    fn fields(&self, cx: &App) -> Fields {
        Fields {
            to: self.to.read(cx).text().to_string(),
            cc: self.cc.read(cx).text().to_string(),
            bcc: self.bcc.read(cx).text().to_string(),
            subject: self.subject.read(cx).text().to_string(),
            html: self.html.clone(),
            text: self.text.clone(),
            from: self.from.clone(),
            reply_to_message_id: self.reply_to_message_id.clone(),
            attachments: self.attachments.clone(),
        }
    }

    fn field_event(
        &mut self,
        field: Field,
        event: &TextFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextFieldEvent::Changed => self.changed(cx),
            TextFieldEvent::Cancel => self.close(&CloseComposer, window, cx),
            TextFieldEvent::Tab => {
                let next = match field {
                    Field::To if self.show_cc => Some(&self.cc),
                    Field::To | Field::Cc if self.show_bcc => Some(&self.bcc),
                    Field::To | Field::Cc | Field::Bcc => Some(&self.subject),
                    Field::Subject => None,
                };
                match next {
                    Some(next) => {
                        let focus = next.focus_handle(cx);
                        window.focus(&focus, cx);
                    }
                    None => self.focus_editor(window, cx),
                }
            }
            TextFieldEvent::Click => {
                if field != Field::Subject {
                    self.recipients_collapsed = false;
                    cx.notify();
                }
            }
            TextFieldEvent::Submit(_) | TextFieldEvent::Up | TextFieldEvent::Down => {}
        }
    }

    fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            let focus = editor.view.focus_handle(cx);
            window.focus(&focus, cx);
            editor.run("window.fluxmailEditor.focus();".into());
        }
    }

    fn editor_message(
        &mut self,
        message: EditorMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match message {
            EditorMessage::Loaded => {
                log::info!("the editor page loaded");
                let theme = self.theme;
                let mut focus = false;
                if let Some(editor) = &mut self.editor {
                    let first = editor.set_loaded();
                    editor.set_theme(&theme);
                    if let Some(reply) = &self.reply {
                        editor.set_placeholder(match reply.kind {
                            ReplyKind::Reply => "Write a reply",
                            ReplyKind::ReplyAll => "Reply to everyone",
                            ReplyKind::Forward => "Add a message",
                        });
                        focus = first && !reply.shows_fields();
                    }
                    if let Some(draft) = self.pending_draft.take() {
                        editor.open_draft(&draft);
                    } else if !first {
                        // A reloaded page is empty, so bring back the message.
                        editor.set_content(&self.html, false);
                    }
                }
                if focus {
                    self.focus_editor(window, cx);
                }
            }
            EditorMessage::Change { html, text } => {
                log::debug!("message changed: {} characters", text.chars().count());
                self.html = html;
                self.text = text;
                self.changed(cx);
            }
            EditorMessage::Content { html, text } => {
                self.html = html;
                self.text = text;
            }
            EditorMessage::State(state) => {
                self.format = state;
                cx.notify();
            }
            EditorMessage::Key {
                key: EditorKey::Send,
            } => self.send(&SendMessage, window, cx),
            EditorMessage::Key {
                key: EditorKey::Escape,
            } => self.close(&CloseComposer, window, cx),
            // A reply's fields stay open, as in the Electron quick reply.
            EditorMessage::Focus => {
                self.recipients_collapsed = self.mode != Mode::Reply;
                cx.notify();
            }
            EditorMessage::Draft(draft) => self.opened_draft(*draft, window, cx),
            EditorMessage::Ended => {
                if let Some(editor) = &mut self.editor {
                    editor.content_process_ended();
                }
            }
        }
    }

    /// Fills the composer from the saved draft the editor page opened. This is the saved state,
    /// so it is not a change to save.
    fn opened_draft(&mut self, draft: OpenedDraft, window: &mut Window, cx: &mut Context<Self>) {
        log::debug!(
            "draft opened: {} characters, {} attachments",
            draft.text.chars().count(),
            draft.attachments.len()
        );
        for (field, text) in [
            (&self.to, &draft.to),
            (&self.cc, &draft.cc),
            (&self.bcc, &draft.bcc),
        ] {
            field.update(cx, |field, cx| field.set_text(text, window, cx));
        }
        self.show_cc = !draft.cc.is_empty();
        self.show_bcc = !draft.bcc.is_empty();
        self.recipients_collapsed = !draft.to.is_empty();
        self.html = draft.html;
        self.text = draft.text;
        self.reply_to_message_id = draft.reply_to_message_id;
        // Tokens for inline images only the quote showed go now, as the Electron composer drops
        // them.
        let kept: Vec<&str> = draft
            .attachments
            .iter()
            .filter_map(|attachment| attachment["token"].as_str())
            .collect();
        let dropped: Vec<Value> = self
            .attachments
            .drain(..)
            .filter(|attachment| {
                attachment["token"]
                    .as_str()
                    .is_none_or(|token| !kept.contains(&token))
            })
            .collect();
        release_attachments(&self.bridge, &dropped);
        self.attachments = draft.attachments;
        cx.notify();
    }

    /// Notes a change and saves the draft once changes stop for 1.5 seconds.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// Saves the draft in 1.5 seconds if it has changed by then. A failed send or close calls
    /// this too, since it stopped the autosave that was waiting.
    fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        if self.mode == Mode::Reply {
            return;
        }
        self.autosave = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| {
                if this.finishing || this.revision == this.saved_revision {
                    return;
                }
                if !this.fields(cx).has_content() && this.draft_id.is_none() {
                    return;
                }
                // The save runs on its own. `save_draft` records its result.
                drop(this.save_draft(cx));
            })
            .ok();
        });
    }

    /// Lets the user carry on after a send, close or discard failed.
    fn resume(&mut self, cx: &mut Context<Self>) {
        self.finishing = false;
        self.schedule_autosave(cx);
    }

    /// Saves the draft after any save already running, and reports a failure to the window.
    fn save_draft(&mut self, cx: &mut Context<Self>) -> Save {
        let fields = self.fields(cx);
        let revision = self.revision;
        let bridge = self.bridge.clone();
        let account_id = self.account_id.clone();
        let known_draft = self.draft_id.clone();
        let previous = self.save.clone();
        let save: Save = async move {
            // A new draft's later saves update the draft its first save made.
            let pending = match previous {
                Some(previous) => previous.await.ok(),
                None => None,
            };
            let (mut input, _) = compose_input(&bridge, &account_id, &fields)
                .await
                .map_err(|error| error.to_string())?;
            if let Some(draft_id) = known_draft.or(pending) {
                input["draftId"] = draft_id.into();
            }
            bridge
                .request::<DraftResult>("fluxmail:draft:save", input)
                .await
                .map(|result| result.draft_id)
                .map_err(|error| error.to_string())
        }
        .boxed_local()
        .shared();
        self.save = Some(save.clone());
        cx.notify();
        let watched = save.clone();
        cx.spawn(async move |this, cx| {
            let result = watched.clone().await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(draft_id) => {
                        log::debug!("draft saved");
                        this.draft_id = Some(draft_id);
                        this.saved_revision = this.saved_revision.max(revision);
                    }
                    Err(message) => cx.emit(ComposerEvent::Error(message)),
                }
                if this.save.as_ref().is_some_and(|save| save.ptr_eq(&watched)) {
                    this.save = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        save
    }

    /// Sends the message, after the undo delay when the user set one.
    pub fn send(&mut self, _: &SendMessage, _: &mut Window, cx: &mut Context<Self>) {
        if self.finishing {
            return;
        }
        if let Some(reply) = self.reply.clone() {
            return self.send_reply(reply, cx);
        }
        self.finishing = true;
        self.sending = true;
        self.autosave = Task::ready(());
        cx.notify();
        let fields = self.fields(cx);
        let bridge = self.bridge.clone();
        let account_id = self.account_id.clone();
        let known_draft = self.draft_id.clone();
        let save = self.save.clone();
        let delay = self.undo_send_delay;
        cx.spawn(async move |this, cx| {
            let delivered = async {
                let (mut input, parsed) = compose_input(&bridge, &account_id, &fields)
                    .await
                    .map_err(|error| error.to_string())?;
                validate(&parsed, &fields)?;
                let pending = match save {
                    Some(save) => save.await.ok(),
                    None => None,
                };
                if let Some(draft_id) = known_draft.or(pending) {
                    input["draftId"] = draft_id.into();
                }
                if delay == 0 {
                    bridge
                        .request::<Value>("fluxmail:draft:send", input)
                        .await
                        .map_err(|error| error.to_string())?;
                    return Ok(Delivery::Sent);
                }
                input["delaySeconds"] = delay.into();
                let scheduled = bridge
                    .request::<ScheduledResult>("fluxmail:draft:schedule", input)
                    .await
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>(Delivery::Undo {
                    schedule_id: scheduled.schedule_id,
                    send_at: scheduled.send_at,
                })
            }
            .await;
            this.update(cx, |this, cx| {
                this.sending = false;
                match delivered {
                    Ok(delivery) => cx.emit(ComposerEvent::Delivered(delivery)),
                    Err(message) => {
                        this.resume(cx);
                        cx.emit(ComposerEvent::Error(message));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Closes a new message. A draft in the reading pane stays open, as in the Electron app.
    pub fn close(&mut self, _: &CloseComposer, _: &mut Window, cx: &mut Context<Self>) {
        match self.mode {
            Mode::Dialog => self.finish(cx),
            Mode::Draft => {}
            Mode::Reply => self.cancel(cx),
        }
    }

    /// Drops a reply or forward.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.sending {
            cx.emit(ComposerEvent::Closed);
        }
    }

    /// Sends a reply or forward with the Electron quick reply's checks and wording. A reply with
    /// nothing written, or a forward with no recipient, does nothing, as its disabled Send button
    /// does in the Electron app.
    fn send_reply(&mut self, reply: ReplyTarget, cx: &mut Context<Self>) {
        let fields = self.fields(cx);
        let forwarding = reply.kind == ReplyKind::Forward;
        let blank = |text: &str| text.trim().is_empty();
        if (!forwarding && blank(&fields.text))
            || (forwarding && blank(&fields.to) && blank(&fields.cc) && blank(&fields.bcc))
        {
            return;
        }
        self.finishing = true;
        self.sending = true;
        cx.notify();
        let bridge = self.bridge.clone();
        let account_id = self.account_id.clone();
        let delay = self.undo_send_delay;
        cx.spawn(async move |this, cx| {
            let delivered = async {
                let parsed: Vec<ParsedField> = bridge
                    .request(
                        "fluxmail:native:addresses:parse",
                        json!([fields.to, fields.cc, fields.bcc]),
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                let [to, cc, bcc] = parsed.as_slice() else {
                    return Err("Fluxmail could not read the recipients.".to_string());
                };
                if reply.shows_fields() && parsed.iter().any(|field| field.invalid) {
                    return Err(if reply.names_recipients {
                        "Fluxmail cannot send to the reply address on this message. Correct it and try again."
                    } else {
                        "Check the recipient addresses and try again."
                    }
                    .into());
                }
                if forwarding && parsed.iter().all(|field| field.addresses.is_empty()) {
                    return Ok(None);
                }
                // Without a To recipient the sidecar would work one out from the message again,
                // which is where the address it can't send to came from.
                if reply.names_recipients && to.addresses.is_empty() {
                    return Err("Add a recipient before sending this reply.".into());
                }
                let request = reply_request(&reply, &account_id, &fields, [to, cc, bcc], delay);
                let delivery = match request {
                    ReplyRequest::Forward(input) => bridge
                        .request::<Option<ScheduledResult>>("fluxmail:mail:forward", input)
                        .await
                        .map_err(|error| error.to_string())?
                        .map(Delivery::from),
                    ReplyRequest::Schedule(input) => Some(
                        bridge
                            .request::<ScheduledResult>("fluxmail:draft:schedule", input)
                            .await
                            .map_err(|error| error.to_string())?
                            .into(),
                    ),
                    ReplyRequest::Send(input) => {
                        bridge
                            .request::<Value>("fluxmail:draft:send", input)
                            .await
                            .map_err(|error| error.to_string())?;
                        None
                    }
                };
                Ok(Some(delivery.unwrap_or(Delivery::Sent)))
            }
            .await;
            this.update(cx, |this, cx| {
                this.sending = false;
                match delivered {
                    Ok(Some(delivery)) => cx.emit(ComposerEvent::Delivered(delivery)),
                    Ok(None) => this.finishing = false,
                    Err(message) => {
                        this.finishing = false;
                        cx.emit(ComposerEvent::Error(message));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Saves any change and then emits [`ComposerEvent::Closed`]. A failed save keeps the
    /// composer open and reports the error.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        if self.finishing {
            return;
        }
        self.finishing = true;
        self.autosave = Task::ready(());
        let running = self.save.clone();
        cx.spawn(async move |this, cx| {
            let pending = match running {
                Some(running) => match running.await {
                    Ok(draft_id) => Some(draft_id),
                    Err(_) => {
                        this.update(cx, |this, cx| this.resume(cx)).ok();
                        return;
                    }
                },
                None => None,
            };
            let Ok(save) = this.update(cx, |this, cx| {
                let has_draft = this.draft_id.is_some() || pending.is_some();
                (this.revision != this.saved_revision
                    && (this.fields(cx).has_content() || has_draft))
                    .then(|| this.save_draft(cx))
            }) else {
                return;
            };
            if let Some(save) = save
                && let Err(message) = save.await
            {
                log::debug!("the draft didn't save on close: {message}");
                this.update(cx, |this, cx| this.resume(cx)).ok();
                return;
            }
            this.update(cx, |_, cx| cx.emit(ComposerEvent::Closed)).ok();
        })
        .detach();
    }

    /// Deletes the draft, if one was saved, and closes.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        self.finishing = true;
        self.autosave = Task::ready(());
        let running = self.save.clone();
        let known_draft = self.draft_id.clone();
        let bridge = self.bridge.clone();
        let account_id = self.account_id.clone();
        cx.spawn(async move |this, cx| {
            let discarded = async {
                let pending = match running {
                    Some(running) => Some(running.await?),
                    None => None,
                };
                if let Some(draft_id) = known_draft.or(pending) {
                    bridge
                        .request::<Value>(
                            "fluxmail:draft:delete",
                            json!({ "accountId": account_id, "draftId": draft_id }),
                        )
                        .await
                        .map_err(|error| error.to_string())?;
                }
                Ok::<_, String>(())
            }
            .await;
            this.update(cx, |this, cx| match discarded {
                Ok(()) => cx.emit(ComposerEvent::Closed),
                Err(message) => {
                    this.resume(cx);
                    cx.emit(ComposerEvent::Error(message));
                }
            })
            .ok();
        })
        .detach();
    }

    fn command(&mut self, command: &'static str) {
        if let Some(editor) = &mut self.editor {
            editor.command(command);
        }
    }

    /// Removes the link at the caret, or asks for an address to link the selection to.
    fn toggle_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.format.link {
            self.command("unsetLink");
            return;
        }
        let theme = self.theme;
        let field = cx.new(|cx| TextField::new(theme, cx).placeholder("Link address"));
        let subscription = cx.subscribe_in(&field, window, |this, _, event, window, cx| {
            match event {
                TextFieldEvent::Submit(href) => {
                    let href = href.trim().to_string();
                    this.link = None;
                    if let Some(editor) = &mut this.editor
                        && !href.is_empty()
                    {
                        editor.set_link(&href);
                    }
                    this.focus_editor(window, cx);
                }
                TextFieldEvent::Cancel => {
                    this.link = None;
                    this.focus_editor(window, cx);
                }
                _ => return,
            }
            cx.notify();
        });
        self._subscriptions.push(subscription);
        let focus = field.focus_handle(cx);
        window.focus(&focus, cx);
        self.link = Some(field);
        cx.notify();
    }

    fn title(&self, cx: &App) -> SharedString {
        let subject = self.subject.read(cx).text().trim();
        if subject.is_empty() {
            "New message".into()
        } else {
            subject.to_string().into()
        }
    }

    fn status(&self) -> &'static str {
        match (self.mode, self.save.is_some(), self.draft_id.is_some()) {
            (Mode::Dialog, true, _) => "Saving draft...",
            (Mode::Dialog, false, true) => "Draft saved",
            (Mode::Draft, true, _) => "Saving...",
            (Mode::Draft, false, true) => "Saved",
            (Mode::Reply, ..) | (_, false, false) => "",
        }
    }

    fn remove_attachment(&mut self, token: &str, cx: &mut Context<Self>) {
        let (removed, kept) = self
            .attachments
            .drain(..)
            .partition(|attachment| attachment["token"] == token);
        self.attachments = kept;
        release_attachments(&self.bridge, &removed);
        if let Some(reply) = &mut self.reply {
            reply.attachments_changed = true;
        }
        self.changed(cx);
    }

    /// The attached files, each with a button that removes it.
    fn render_attachments(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.attachments.is_empty() {
            return None;
        }
        let theme = self.theme;
        Some(
            div()
                .flex_none()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .px(px(17.))
                .py(px(9.))
                .children(
                    self.attachments
                        .iter()
                        .enumerate()
                        .map(|(index, attachment)| {
                            let token =
                                attachment["token"].as_str().unwrap_or_default().to_string();
                            let filename = attachment["filename"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string();
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(theme.hairline)
                                .bg(theme.field)
                                .text_size(px(11.))
                                .text_color(theme.ink_soft)
                                .child(
                                    svg()
                                        .path("icons/paperclip.svg")
                                        .size(px(13.))
                                        .text_color(theme.ink_soft),
                                )
                                .child(filename)
                                .child(
                                    div()
                                        .id(("remove-attachment", index))
                                        .px(px(3.))
                                        .rounded(px(4.))
                                        .cursor_pointer()
                                        .text_color(theme.muted)
                                        .hover(|button| button.text_color(theme.ink))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.remove_attachment(&token, cx)
                                            },
                                        ))
                                        .child("×"),
                                )
                        }),
                ),
        )
    }

    fn render_row(&self, label: &'static str, field: &Entity<TextField>) -> gpui::Div {
        let theme = self.theme;
        div()
            .min_h(px(39.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(theme.hairline_soft)
            .child(field_label(label, theme))
            .child(div().flex_1().min_w_0().child(field.clone()))
    }

    fn render_recipients(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        if self.recipients_collapsed {
            let fields = self.fields(cx);
            let mut summary = if fields.to.is_empty() {
                "No recipients".to_string()
            } else {
                fields.to.clone()
            };
            if !fields.cc.is_empty() {
                summary.push_str(&format!(", Cc: {}", fields.cc));
            }
            if !fields.bcc.is_empty() {
                summary.push_str(&format!(", Bcc: {}", fields.bcc));
            }
            return div()
                .id("recipient-summary")
                .min_h(px(39.))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(theme.hairline_soft)
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.recipients_collapsed = false;
                    let focus = this.to.focus_handle(cx);
                    window.focus(&focus, cx);
                    cx.notify();
                }))
                .child(field_label("To", theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .child(summary),
                )
                .into_any_element();
        }
        let reveal = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(6.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(10.))
                .text_color(theme.muted)
                .hover(|button| button.bg(theme.field).text_color(theme.ink))
                .child(label)
        };
        div()
            .child(
                self.render_row("To", &self.to).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .when(!self.show_cc, |actions| {
                            actions.child(reveal("show-cc", "Cc").on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| {
                                    this.show_cc = true;
                                    let focus = this.cc.focus_handle(cx);
                                    window.focus(&focus, cx);
                                    cx.notify();
                                },
                            )))
                        })
                        .when(!self.show_bcc, |actions| {
                            actions.child(reveal("show-bcc", "Bcc").on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| {
                                    this.show_bcc = true;
                                    let focus = this.bcc.focus_handle(cx);
                                    window.focus(&focus, cx);
                                    cx.notify();
                                },
                            )))
                        }),
                ),
            )
            .when(self.show_cc, |rows| {
                rows.child(self.render_row("Cc", &self.cc))
            })
            .when(self.show_bcc, |rows| {
                rows.child(self.render_row("Bcc", &self.bcc))
            })
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let format = self.format;
        let button = |id: &'static str, icon: &'static str, active: bool, enabled: bool| {
            div()
                .id(id)
                .size(px(30.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .text_color(if active { theme.ink } else { theme.muted })
                .when(active, |button| button.bg(theme.field_strong))
                .when(enabled, |button| {
                    button
                        .cursor_pointer()
                        .hover(|button| button.bg(theme.field_strong).text_color(theme.ink))
                })
                .when(!enabled, |button| button.opacity(0.35))
                // Keeps the message focused, so the command applies to its selection.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(svg().path(icon).size(px(16.)).text_color(if active {
                    theme.ink
                } else {
                    theme.muted
                }))
        };
        let command = |id: &'static str, icon: &'static str, active: bool, name: &'static str| {
            button(id, icon, active, true)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| this.command(name)))
        };
        let separator = || {
            div()
                .w(px(1.))
                .h(px(18.))
                .mx(px(3.))
                .flex_none()
                .bg(theme.hairline)
        };
        let send_label = if self.sending { "Sending..." } else { "Send" };
        let send = div()
            .id("send")
            .h(px(37.))
            .min_w(px(92.))
            .px(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .rounded(px(9.))
            .bg(theme.accent)
            .text_color(gpui::white())
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .when(self.sending, |button| button.opacity(0.52))
            .when(!self.sending, |button| {
                button
                    .cursor_pointer()
                    .hover(|button| button.bg(theme.accent_deep))
            })
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.send(&SendMessage, window, cx)),
            )
            .child(
                svg()
                    .path("icons/send.svg")
                    .size(px(16.))
                    .text_color(gpui::white()),
            )
            .child(send_label);
        let tools = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(command("bold", "icons/bold.svg", format.bold, "bold"))
            .child(command(
                "italic",
                "icons/italic.svg",
                format.italic,
                "italic",
            ))
            .child(command(
                "underline",
                "icons/underline.svg",
                format.underline,
                "underline",
            ))
            .child(separator())
            .child(command(
                "bullet-list",
                "icons/list.svg",
                format.bullet_list,
                "bulletList",
            ))
            .child(command(
                "ordered-list",
                "icons/list-ordered.svg",
                format.ordered_list,
                "orderedList",
            ))
            .child(separator())
            .child(
                button("link", "icons/link.svg", format.link, true).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_link(window, cx)),
                ),
            )
            .child(separator())
            .child(
                button("undo", "icons/undo-2.svg", false, format.can_undo).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, _| {
                        if format.can_undo {
                            this.command("undo")
                        }
                    },
                )),
            )
            .child(
                button("redo", "icons/redo-2.svg", false, format.can_redo).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, _| {
                        if format.can_redo {
                            this.command("redo")
                        }
                    },
                )),
            );
        let footer = div()
            .min_h(px(54.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(9.))
            .border_t_1()
            .border_color(theme.hairline_soft)
            .bg(mix(theme.panel, theme.paper, 0.62));
        // A reply puts its toolbar first and Cancel beside Send, as the Electron quick reply does.
        if self.mode == Mode::Reply {
            return footer
                .child(tools)
                .child(div().flex_1())
                .child(
                    div()
                        .id("cancel-reply")
                        .h(px(35.))
                        .px(px(13.))
                        .flex()
                        .items_center()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(theme.hairline)
                        .bg(theme.paper)
                        .text_size(px(11.))
                        .font_weight(FontWeight(560.))
                        .text_color(theme.ink_soft)
                        .cursor_pointer()
                        .hover(|button| button.bg(theme.accent_faint).text_color(theme.accent_deep))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx)))
                        .child("Cancel"),
                )
                .child(send);
        }
        footer
            .child(send)
            .child(tools)
            .child(div().flex_1())
            .child(super::icon_button(
                "discard",
                "icons/trash.svg",
                theme.muted,
                theme,
                {
                    let this = cx.entity().downgrade();
                    move |_, _, cx| {
                        this.update(cx, |this, cx| this.discard(cx)).ok();
                    }
                },
            ))
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let status = self.status();
        let header = match self.mode {
            Mode::Reply => None,
            Mode::Dialog => Some(
                div().min_h(px(46.)).pl(px(17.)).pr(px(9.)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(self.title(cx)),
                ),
            ),
            Mode::Draft => Some(
                div()
                    .min_h(px(40.))
                    .px(px(17.))
                    .border_b_1()
                    .border_color(theme.hairline_soft)
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight(680.))
                            .text_color(theme.danger)
                            .child("Draft"),
                    ),
            ),
        }
        .map(|header| {
            header
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .when(!status.is_empty(), |header| {
                    header.child(
                        div()
                            .flex_none()
                            .text_size(px(9.))
                            .text_color(theme.muted)
                            .child(status),
                    )
                })
                .when(self.mode == Mode::Dialog, |header| {
                    header.child(super::icon_button(
                        "close-compose",
                        "icons/x.svg",
                        theme.muted,
                        theme,
                        {
                            let this = cx.entity().downgrade();
                            move |_, window, cx| {
                                this.update(cx, |this, cx| this.close(&CloseComposer, window, cx))
                                    .ok();
                            }
                        },
                    ))
                })
        });
        // A reply shows recipient fields only for a forward or when it names its recipients, and
        // a subject only for a forward.
        let reply = self.reply.as_ref();
        let shows_fields = reply.is_none_or(ReplyTarget::shows_fields);
        let shows_subject = reply.is_none_or(|reply| reply.kind == ReplyKind::Forward);
        let panel = div()
            .id("compose")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::send))
            .on_action(cx.listener(Self::close))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme.paper)
            .text_color(theme.ink)
            .children(header)
            .when(shows_fields, |panel| {
                panel.child(
                    div()
                        .flex_none()
                        .px(px(17.))
                        .pt(px(4.))
                        .child(self.render_recipients(cx))
                        .when(shows_subject, |fields| {
                            fields.child(self.render_row("Subject", &self.subject))
                        }),
                )
            })
            // The web view sizes itself to its parent, so the parent needs a definite size
            // rather than one that flex layout works out.
            .child(
                div().flex_1().min_h_0().relative().child(
                    div()
                        .absolute()
                        .inset_0()
                        .children(self.editor.as_ref().map(|editor| editor.view.clone())),
                ),
            )
            .children(self.render_attachments(cx))
            .children(self.link.clone().map(|link| {
                div()
                    .flex_none()
                    .px(px(14.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_t_1()
                    .border_color(theme.hairline_soft)
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(theme.muted)
                            .child("Link address"),
                    )
                    .child(div().flex_1().child(link))
            }))
            .child(self.render_footer(cx));
        if self.mode != Mode::Dialog {
            return panel
                .size_full()
                .rounded(px(14.))
                .border_1()
                .border_color(theme.hairline)
                .shadow_sm()
                .into_any_element();
        }
        let viewport = window.viewport_size();
        let width = (viewport.width - px(48.)).min(px(670.));
        let height = (viewport.height - px(70.)).min(px(690.));
        let backdrop = if theme.dark {
            rgba(0x0000008f)
        } else {
            rgba(0x191b1857)
        };
        div()
            .id("compose-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(backdrop)
            .flex()
            .items_end()
            .justify_end()
            .p(px(24.))
            .child(panel.w(width).h(height).rounded(px(17.)).shadow_lg())
            .into_any_element()
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        release_attachments(&self.bridge, &self.attachments);
    }
}

/// Lets the sidecar forget attachment tokens the composer no longer holds.
pub(super) fn release_attachments(bridge: &Bridge, attachments: &[Value]) {
    let tokens: Vec<&Value> = attachments
        .iter()
        .map(|attachment| &attachment["token"])
        .filter(|token| token.is_string())
        .collect();
    if tokens.is_empty() {
        return;
    }
    // The request goes out now. Nothing waits for its answer.
    drop(bridge.request::<Value>("fluxmail:attachment:release", json!(tokens)));
}

/// Reads the recipient fields with the sidecar and builds the input that saving and sending
/// take, without a draft ID.
async fn compose_input(
    bridge: &Bridge,
    account_id: &str,
    fields: &Fields,
) -> anyhow::Result<(Value, Vec<ParsedField>)> {
    let parsed: Vec<ParsedField> = bridge
        .request(
            "fluxmail:native:addresses:parse",
            json!([fields.to, fields.cc, fields.bcc]),
        )
        .await?;
    let [to, cc, bcc] = parsed.as_slice() else {
        anyhow::bail!("Fluxmail could not read the recipients.");
    };
    let input = json!({
        "accountId": account_id,
        "to": to.addresses,
        "cc": cc.addresses,
        "bcc": bcc.addresses,
        "subject": fields.subject,
        "html": fields.html,
        "text": fields.text,
        "attachments": fields.attachments,
        "recipientFields": { "to": fields.to, "cc": fields.cc, "bcc": fields.bcc },
    });
    let mut input = input;
    if let Some(from) = &fields.from {
        input["from"] = from.as_str().into();
    }
    if let Some(reply_to_message_id) = &fields.reply_to_message_id {
        input["replyToMessageId"] = reply_to_message_id.as_str().into();
    }
    Ok((input, parsed))
}

impl From<ScheduledResult> for Delivery {
    fn from(scheduled: ScheduledResult) -> Self {
        Delivery::Undo {
            schedule_id: scheduled.schedule_id,
            send_at: scheduled.send_at,
        }
    }
}

enum ReplyRequest {
    Forward(Value),
    Schedule(Value),
    Send(Value),
}

/// The request that sends a reply or forward. A reply lists its recipients only when it names
/// them. Otherwise the sidecar works them out from the message, with everyone for Reply all.
fn reply_request(
    reply: &ReplyTarget,
    account_id: &str,
    fields: &Fields,
    [to, cc, bcc]: [&ParsedField; 3],
    delay: u32,
) -> ReplyRequest {
    let mut input = if reply.kind == ReplyKind::Forward {
        json!({
            "target": { "accountId": account_id, "threadId": reply.thread_id },
            "messageId": reply.message_id,
            "to": to.addresses,
            "cc": cc.addresses,
            "bcc": bcc.addresses,
            "subject": fields.subject,
            "text": fields.text,
            "html": fields.html,
            "attachments": fields.attachments,
            "includeAttachments": false,
        })
    } else {
        let mut input = json!({
            "accountId": account_id,
            "to": if reply.names_recipients { to.addresses.clone() } else { Vec::new() },
            "subject": fields.subject,
            "text": fields.text,
            "html": fields.html,
            "replyToMessageId": reply.message_id,
            "replyAll": reply.kind == ReplyKind::ReplyAll,
            "attachments": fields.attachments,
        });
        if reply.names_recipients {
            for (key, field) in [("cc", cc), ("bcc", bcc)] {
                if !field.addresses.is_empty() {
                    input[key] = json!(field.addresses);
                }
            }
        }
        input
    };
    if let Some(from) = &fields.from {
        input["from"] = from.as_str().into();
    }
    if delay > 0 {
        input["delaySeconds"] = delay.into();
    }
    match reply.kind {
        ReplyKind::Forward => ReplyRequest::Forward(input),
        _ if delay > 0 => ReplyRequest::Schedule(input),
        _ => ReplyRequest::Send(input),
    }
}

/// The Electron composer's checks before sending.
fn validate(parsed: &[ParsedField], fields: &Fields) -> Result<(), String> {
    if parsed.iter().any(|field| field.invalid) {
        return Err("Check the recipient addresses and try again.".into());
    }
    let has_recipient = parsed.iter().any(|field| !field.addresses.is_empty());
    if !has_recipient || fields.text.trim().is_empty() {
        return Err("Add a recipient and write a message before sending.".into());
    }
    Ok(())
}

/// The name in front of a compose field, such as "To".
fn field_label(label: &'static str, theme: Theme) -> gpui::Div {
    div()
        .w(px(58.))
        .flex_none()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted)
        .child(label)
}

/// `color-mix(in srgb, a weight, b)`.
fn mix(a: gpui::Rgba, b: gpui::Rgba, weight: f32) -> gpui::Rgba {
    let blend = |a: f32, b: f32| a * weight + b * (1. - weight);
    gpui::Rgba {
        r: blend(a.r, b.r),
        g: blend(a.g, b.g),
        b: blend(a.b, b.b),
        a: blend(a.a, b.a),
    }
}

impl super::MailWindow {
    /// Opens a new message from the first account, as the Electron app does with no account
    /// chosen. A composer that is already open keeps its message.
    pub(super) fn open_compose(
        &mut self,
        _: &super::Compose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.is_some() {
            return;
        }
        let Some(bootstrap) = &self.bootstrap else {
            return;
        };
        let Some(account) = bootstrap.accounts.first() else {
            return;
        };
        let account_id = account.id.clone();
        let delay = bootstrap.preferences.undo_send_delay_seconds;
        let bridge = self.bridge.clone();
        let theme = self.theme;
        self.menu = None;
        let composer =
            cx.new(|cx| Composer::new(bridge, theme, account_id, delay, Seed::New, window, cx));
        let events = cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            this.composer_event(event, window, cx)
        });
        log::debug!("composer opened");
        self.composer = Some((composer, events));
        cx.notify();
    }

    fn composer_event(
        &mut self,
        event: &ComposerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ComposerEvent::Error(message) => {
                self.show_toast(message.clone(), None, cx);
                return;
            }
            ComposerEvent::Closed => log::debug!("composer closed"),
            ComposerEvent::Delivered(delivery) => self.show_delivered(delivery, cx),
        }
        self.composer = None;
        window.focus(&self.focus, cx);
        self.load_bootstrap(false, cx);
        self.reload_threads(cx);
    }

    /// Says the message was sent, with Undo while it waits out the undo delay.
    pub(super) fn show_delivered(&mut self, delivery: &Delivery, cx: &mut Context<Self>) {
        match delivery {
            Delivery::Sent => self.show_delivery("Message sent.", None, super::TOAST_DURATION, cx),
            Delivery::Undo {
                schedule_id,
                send_at,
            } => {
                let until = chrono::DateTime::parse_from_rfc3339(send_at)
                    .ok()
                    .and_then(|send_at| {
                        (send_at.with_timezone(&chrono::Utc) - chrono::Utc::now())
                            .to_std()
                            .ok()
                    })
                    .unwrap_or_default();
                self.show_delivery("Message sent.", Some(schedule_id.clone()), until, cx);
            }
        }
    }

    /// Shows a sent message's notice for `duration`. With a schedule, the notice offers Undo
    /// until the message goes, and then the list reloads to show it in Sent, as the Electron app
    /// does.
    fn show_delivery(
        &mut self,
        text: &str,
        schedule_id: Option<String>,
        duration: Duration,
        cx: &mut Context<Self>,
    ) {
        log::debug!("delivery {text:?}, undo {}", schedule_id.is_some());
        let sending = schedule_id.is_some();
        let dismiss = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            this.update(cx, |this, cx| {
                this.delivery = None;
                if sending {
                    this.load_bootstrap(false, cx);
                    this.reload_threads(cx);
                }
                cx.notify();
            })
            .ok();
        });
        self.delivery = Some(super::Toast {
            text: text.to_string().into(),
            undo_token: schedule_id,
            _dismiss: dismiss,
        });
        cx.notify();
    }

    /// Cancels the message in its undo delay, which leaves it in Drafts.
    pub(super) fn undo_send(&mut self, cx: &mut Context<Self>) {
        let Some(schedule_id) = self
            .delivery
            .as_mut()
            .and_then(|delivery| delivery.undo_token.take())
        else {
            return;
        };
        let request = self.bridge.request::<Value>(
            "fluxmail:draft:cancel-scheduled",
            json!({ "scheduleId": schedule_id }),
        );
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| match result {
                Ok(_) => {
                    // The draft can open in the reading pane again.
                    this.finished_draft = None;
                    this.show_delivery(
                        "Sending canceled. The message is in Drafts.",
                        None,
                        super::TOAST_DURATION,
                        cx,
                    );
                    this.load_bootstrap(false, cx);
                    this.reload_threads(cx);
                }
                Err(error) => {
                    this.delivery = None;
                    this.show_toast(error.to_string(), None, cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Runs a demo step on the open composer.
    pub(super) fn demo_compose(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            Step::Compose => return self.open_compose(&super::Compose, window, cx),
            Step::Reply(kind) => return self.open_reply(kind, window, cx),
            Step::UndoSend => return self.undo_send(cx),
            _ => {}
        }
        // The steps act on the new-message composer, or else on the reading pane's draft or reply.
        let Some(composer) = self
            .composer
            .as_ref()
            .map(|(composer, _)| composer.clone())
            .or_else(|| self.draft.as_ref().map(|draft| draft.composer.clone()))
            .or_else(|| self.reply.as_ref().map(|reply| reply.composer.clone()))
        else {
            log::warn!("the demo step needs an open composer");
            return;
        };
        composer.update(cx, |composer, cx| match step {
            Step::ComposeField(name, text) => composer.demo_set_field(&name, &text, window, cx),
            Step::ComposeBody(text) => composer.demo_type(&text, window, cx),
            Step::Send => composer.send(&SendMessage, window, cx),
            Step::CloseCompose => composer.close(&CloseComposer, window, cx),
            Step::DiscardCompose => composer.discard(cx),
            _ => {}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(addresses: usize, invalid: bool) -> ParsedField {
        ParsedField {
            addresses: vec![json!({ "email": "a@example.com" }); addresses],
            invalid,
        }
    }

    #[test]
    fn checks_a_message_before_sending() {
        let fields = Fields {
            text: "Hi".into(),
            ..Fields::default()
        };
        let empty = Fields::default();
        assert_eq!(
            validate(
                &[parsed(1, true), parsed(0, false), parsed(0, false)],
                &fields
            ),
            Err("Check the recipient addresses and try again.".into())
        );
        assert_eq!(
            validate(
                &[parsed(0, false), parsed(0, false), parsed(0, false)],
                &fields
            ),
            Err("Add a recipient and write a message before sending.".into())
        );
        assert_eq!(
            validate(
                &[parsed(1, false), parsed(0, false), parsed(0, false)],
                &empty
            ),
            Err("Add a recipient and write a message before sending.".into())
        );
        assert_eq!(
            validate(
                &[parsed(0, false), parsed(0, false), parsed(1, false)],
                &fields
            ),
            Ok(())
        );
    }

    #[test]
    fn keeps_a_draft_with_any_text() {
        assert!(!Fields::default().has_content());
        assert!(
            Fields {
                bcc: "a@example.com".into(),
                ..Fields::default()
            }
            .has_content()
        );
        assert!(
            !Fields {
                subject: "  ".into(),
                ..Fields::default()
            }
            .has_content()
        );
    }

    #[test]
    fn mixes_colors() {
        let mixed = mix(gpui::rgb(0xffffff), gpui::rgb(0x000000), 0.62);
        assert!((mixed.r - 0.62).abs() < 1e-6);
    }

    fn target(kind: ReplyKind, names_recipients: bool) -> ReplyTarget {
        ReplyTarget {
            kind,
            thread_id: "t1".into(),
            message_id: "m1".into(),
            names_recipients,
            to: String::new(),
            cc: String::new(),
            subject: "Re: Hi".into(),
            attachments_changed: false,
        }
    }

    #[test]
    fn builds_reply_and_forward_requests() {
        let fields = Fields {
            subject: "Re: Hi".into(),
            text: "Thanks".into(),
            ..Fields::default()
        };
        let (to, none) = (parsed(1, false), parsed(0, false));
        let ReplyRequest::Send(reply) = reply_request(
            &target(ReplyKind::ReplyAll, false),
            "a1",
            &fields,
            [&to, &to, &none],
            0,
        ) else {
            panic!("a reply with no undo delay sends at once");
        };
        // The sidecar works out the recipients of a reply that doesn't name them.
        assert_eq!(reply["to"], json!([]));
        assert!(reply.get("cc").is_none());
        assert_eq!(reply["replyAll"], true);
        assert_eq!(reply["replyToMessageId"], "m1");

        let ReplyRequest::Schedule(named) = reply_request(
            &target(ReplyKind::Reply, true),
            "a1",
            &fields,
            [&to, &to, &none],
            10,
        ) else {
            panic!("a reply with an undo delay is scheduled");
        };
        assert_eq!(named["to"].as_array().unwrap().len(), 1);
        assert_eq!(named["cc"].as_array().unwrap().len(), 1);
        assert!(named.get("bcc").is_none());
        assert_eq!(named["delaySeconds"], 10);

        let ReplyRequest::Forward(forward) = reply_request(
            &target(ReplyKind::Forward, false),
            "a1",
            &fields,
            [&to, &none, &none],
            0,
        ) else {
            panic!("a forward goes through the forward request");
        };
        assert_eq!(
            forward["target"],
            json!({ "accountId": "a1", "threadId": "t1" })
        );
        assert_eq!(forward["includeAttachments"], false);
        assert!(forward.get("delaySeconds").is_none());
    }
}
