//! The composer, like the Electron app's `ComposeDialog`: a new message over the mail window, or a
//! saved draft in the reading pane under its conversation. The fields are GPUI text fields and the
//! message is the TipTap editor in [`EditorView`]. Drafts save 1.5 seconds after a change, one
//! save at a time, and sending waits for the last save so the sent message replaces its draft.

mod sender;

pub use sender::KnownSenders;

use super::composer_motion as motion;

use std::{sync::Arc, time::Duration};

use futures::{
    FutureExt as _, StreamExt as _,
    future::{LocalBoxFuture, Shared},
};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, ClickEvent, Context, ElementId,
    Entity, EventEmitter, Focusable as _, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Rgba, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Task, Window, actions, div, prelude::FluentBuilder as _, px, rgba, svg,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    bridge::Bridge,
    demo::Step,
    editor::{EditorKey, EditorMessage, EditorState, EditorView, ImagePolicy, OpenedDraft},
    model::MailtoFields,
    text_field::{TextField, TextFieldEvent},
    theme::Theme,
};

actions!(composer, [SendMessage, CloseComposer]);

pub const KEY_CONTEXT: &str = "Composer";
const AUTOSAVE_DELAY: Duration = Duration::from_millis(1_500);

pub enum ComposerEvent {
    /// The composer closed, after saving or discarding its draft.
    Closed,
    /// A mailto link in the quoted message asks for a new message.
    Mailto(MailtoFields),
    /// The message was sent, or will be once the undo delay ends.
    Delivered(Delivery),
    Error(String),
}

pub enum Delivery {
    Sent,
    /// Sends at `send_at`, at the end of the undo delay, unless the schedule is canceled first.
    Undo {
        schedule_id: String,
        send_at: String,
        /// The draft that waits, which the conversation shows as the message until it goes.
        draft_id: Option<String>,
    },
    /// Sends at the time the user chose.
    Scheduled {
        schedule_id: String,
        send_at: String,
    },
}

/// When a message goes: now, after the undo delay, or at a time the user chose.
#[derive(Clone, Debug, PartialEq)]
enum Timing {
    Now,
    Delay(u32),
    /// An ISO time in UTC, as the mail service's schema takes it.
    At(String),
}

impl Timing {
    fn new(send_at: Option<String>, undo_send_delay: u32) -> Self {
        match send_at {
            Some(send_at) => Timing::At(send_at),
            None if undo_send_delay > 0 => Timing::Delay(undo_send_delay),
            None => Timing::Now,
        }
    }

    /// Adds `delaySeconds` or `sendAt` to a send request.
    fn apply(&self, input: &mut Value) {
        match self {
            Timing::Now => {}
            Timing::Delay(seconds) => input["delaySeconds"] = (*seconds).into(),
            Timing::At(send_at) => input["sendAt"] = send_at.as_str().into(),
        }
    }

    fn delivery(&self, scheduled: Option<ScheduledResult>) -> Delivery {
        match (self, scheduled) {
            (Timing::Now, _) | (_, None) => Delivery::Sent,
            (Timing::Delay(_), Some(scheduled)) => Delivery::Undo {
                schedule_id: scheduled.schedule_id,
                send_at: scheduled.send_at,
                draft_id: scheduled.draft_id,
            },
            (Timing::At(_), Some(scheduled)) => Delivery::Scheduled {
                schedule_id: scheduled.schedule_id,
                send_at: scheduled.send_at,
            },
        }
    }
}

/// The schedule field's first time: an hour from now, rounded up to five minutes, as in the
/// Electron app.
fn default_schedule_time(now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::Timelike as _;
    let later = now + chrono::Duration::hours(1);
    let minutes = later.minute().div_ceil(5) * 5;
    let rounded = later
        .with_second(0)
        .and_then(|time| time.with_nanosecond(0))
        .and_then(|time| time.with_minute(0))
        .map(|time| time + chrono::Duration::minutes(minutes.into()))
        .unwrap_or(later);
    rounded.format(SCHEDULE_FORMAT).to_string()
}

/// How the schedule field writes a time, in place of the Electron app's date picker.
const SCHEDULE_FORMAT: &str = "%Y-%m-%d %H:%M";

/// Reads the schedule field as local time, in UTC for the mail service, if it is in the future.
fn schedule_time(text: &str, now: chrono::DateTime<chrono::Local>) -> Option<String> {
    let time = chrono::NaiveDateTime::parse_from_str(text.trim(), SCHEDULE_FORMAT).ok()?;
    let time = time.and_local_timezone(chrono::Local).earliest()?;
    (time > now).then(|| {
        time.with_timezone(&chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    })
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
    /// A new message from a mailto link.
    Mailto(MailtoFields),
    Draft(DraftSeed),
    Reply(ReplySeed),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyKind {
    Reply,
    ReplyAll,
    Forward,
}

impl ReplyKind {
    /// What the empty message says, as in the Electron quick reply.
    fn placeholder(self) -> Option<&'static str> {
        Some(match self {
            Self::Reply => "Write a reply",
            Self::ReplyAll => "Reply to everyone",
            Self::Forward => "Add a message",
        })
    }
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
    /// The message replied to or forwarded, which shows under the text behind a toggle.
    pub message: Value,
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
    #[serde(default)]
    draft_id: Option<String>,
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
    /// The time to send at, while the user picks one.
    schedule: Option<Entity<TextField>>,
    /// The addresses the From menu offers.
    senders: sender::Senders,
    /// The message a reply answers, shown under the editor's text behind a toggle.
    quoted: Option<Value>,
    /// Whether the quoted message's remote images load.
    images: ImagePolicy,
    /// Whether the message being sent goes at a chosen time, for the Send button's label.
    scheduling: bool,
    draft_id: Option<String>,
    /// Set once the composer has closed, while it animates out.
    closing: bool,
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
            Seed::Mailto(mailto) => {
                for (field, text) in [
                    (&to, &mailto.to),
                    (&cc, &mailto.cc),
                    (&bcc, &mailto.bcc),
                    (&subject, &mailto.subject),
                ] {
                    field.update(cx, |field, cx| field.set_text(text, window, cx));
                }
            }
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
        let placeholder = match &seed {
            Seed::Reply(reply) => reply.kind.placeholder(),
            _ => None,
        };
        let (editor, messages) = match EditorView::new(&theme, placeholder, window, cx) {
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
            schedule: None,
            scheduling: false,
            senders: sender::Senders::default(),
            quoted: None,
            images: ImagePolicy::default(),
            draft_id: None,
            closing: false,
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
            // The editor page starts with the link's body once it loads.
            Seed::Mailto(mailto) => {
                composer.show_cc = !mailto.cc.is_empty();
                composer.show_bcc = !mailto.bcc.is_empty();
                composer.html = mailto.html;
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
                composer.quoted = Some(reply.message);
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

    /// Marks the composer as closed, for the animation that takes it away.
    pub fn set_closing(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        cx.notify();
    }

    pub fn draft_id(&self) -> Option<&str> {
        self.draft_id.as_deref()
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        for field in [&self.to, &self.cc, &self.bcc, &self.subject]
            .into_iter()
            .chain(self.link.as_ref())
            .chain(self.schedule.as_ref())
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

    /// The fields, for a demo step to log on fake mail.
    pub fn demo_summary(&self, cx: &App) -> String {
        let fields = self.fields(cx);
        format!(
            "from {:?} ({}), to {:?}, cc {:?}, bcc {:?}, subject {:?}, text {:?}, bold {}, attachments {}",
            self.sender_email(),
            self.account_id,
            fields.to,
            fields.cc,
            fields.bcc,
            fields.subject,
            fields.text,
            fields.html.contains("<strong>"),
            fields.attachments.len()
        )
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
            TextFieldEvent::Submit(_)
            | TextFieldEvent::SubmitBack
            | TextFieldEvent::Up
            | TextFieldEvent::Down => {}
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
                    editor.set_image_policy(self.images);
                    if let Some(quoted) = &self.quoted {
                        editor.set_quoted(quoted);
                    }
                    if let Some(reply) = &self.reply {
                        if let Some(placeholder) = reply.kind.placeholder() {
                            editor.set_placeholder(placeholder);
                        }
                        focus = first && !reply.shows_fields();
                    }
                    if let Some(draft) = self.pending_draft.take() {
                        editor.open_draft(&draft);
                    } else if !first || !self.html.is_empty() {
                        // A reloaded page is empty, so bring back the message. A mailto link's
                        // message starts with its body.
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
            EditorMessage::Mailto(mailto) => cx.emit(ComposerEvent::Mailto(mailto)),
            EditorMessage::Link { url } => {
                if let Some(editor) = &mut self.editor {
                    editor.open_link(&url);
                }
            }
            // The service checks that the link is a web or email address before opening it.
            EditorMessage::Open { url } => {
                let request = self
                    .bridge
                    .request::<Value>("fluxmail:system:open-external", json!(url));
                cx.spawn(async move |this, cx| {
                    if let Err(error) = request.await {
                        this.update(cx, |_, cx| cx.emit(ComposerEvent::Error(error.to_string())))
                            .ok();
                    }
                })
                .detach();
            }
            EditorMessage::Proxy { request_id, urls } => self.sign_images(request_id, urls, cx),
            EditorMessage::Log { text } => log::info!("editor: {text}"),
            EditorMessage::Ended => {
                if let Some(editor) = &mut self.editor {
                    editor.content_process_ended();
                }
            }
        }
    }

    pub fn set_image_policy(&mut self, policy: ImagePolicy) {
        if policy == self.images {
            return;
        }
        self.images = policy;
        if let Some(editor) = &mut self.editor {
            editor.set_image_policy(policy);
        }
    }

    /// Asks the mail service to sign the quoted message's remote image URLs through the image
    /// relay, as the reader does, and gives the page the relay URLs.
    fn sign_images(&mut self, request_id: u64, urls: Vec<String>, cx: &mut Context<Self>) {
        let Some(page) = self.editor.as_ref().map(|editor| editor.page()) else {
            return;
        };
        let request = super::sign_relay_urls(&self.bridge, &urls);
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                if let Err(error) = &result {
                    cx.emit(ComposerEvent::Error(error.to_string()));
                }
                if let Some(editor) = &mut this.editor {
                    editor.relayed(page, request_id, result.as_ref().ok());
                }
            })
            .ok();
        })
        .detach();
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
        self.deliver(None, cx);
    }

    /// Sends the message at `send_at`, or else now or after the undo delay.
    fn deliver(&mut self, send_at: Option<String>, cx: &mut Context<Self>) {
        if self.finishing {
            return;
        }
        let timing = Timing::new(send_at, self.undo_send_delay);
        self.scheduling = matches!(timing, Timing::At(_));
        if let Some(reply) = self.reply.clone() {
            return self.send_reply(reply, timing, cx);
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
                if timing == Timing::Now {
                    bridge
                        .request::<Value>("fluxmail:draft:send", input)
                        .await
                        .map_err(|error| error.to_string())?;
                    return Ok(Delivery::Sent);
                }
                timing.apply(&mut input);
                let scheduled = bridge
                    .request::<ScheduledResult>("fluxmail:draft:schedule", input)
                    .await
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>(timing.delivery(Some(scheduled)))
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
    fn send_reply(&mut self, reply: ReplyTarget, timing: Timing, cx: &mut Context<Self>) {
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
                let request = reply_request(&reply, &account_id, &fields, [to, cc, bcc], &timing);
                let scheduled = match request {
                    ReplyRequest::Forward(input) => bridge
                        .request::<Option<ScheduledResult>>("fluxmail:mail:forward", input)
                        .await
                        .map_err(|error| error.to_string())?,
                    ReplyRequest::Schedule(input) => Some(
                        bridge
                            .request::<ScheduledResult>("fluxmail:draft:schedule", input)
                            .await
                            .map_err(|error| error.to_string())?,
                    ),
                    ReplyRequest::Send(input) => {
                        bridge
                            .request::<Value>("fluxmail:draft:send", input)
                            .await
                            .map_err(|error| error.to_string())?;
                        None
                    }
                };
                Ok(Some(timing.delivery(scheduled)))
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
            if let Some(save) = save {
                if let Err(message) = save.await {
                    log::debug!("the draft didn't save on close: {message}");
                    this.update(cx, |this, cx| this.resume(cx)).ok();
                    return;
                }
                log::debug!("the draft saved on close");
            }
            this.update(cx, |_, cx| cx.emit(ComposerEvent::Closed)).ok();
        })
        .detach();
    }

    /// Deletes the draft, if one was saved, and closes. Does nothing while the message is
    /// closing or sending: closing saves the draft again after its last save, which would bring
    /// back a draft deleted here.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        if self.sending || self.finishing {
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

    /// Shows or hides the field for a time to send at, as the Electron app's More send options
    /// button does.
    fn toggle_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedule.take().is_some() {
            self.focus_editor(window, cx);
            return cx.notify();
        }
        let theme = self.theme;
        let field = cx.new(|cx| {
            TextField::new(theme, cx)
                .placeholder("YYYY-MM-DD HH:MM")
                .hint("Press Return to schedule")
        });
        field.update(cx, |field, cx| {
            field.set_text(&default_schedule_time(chrono::Local::now()), window, cx)
        });
        let subscription = cx.subscribe_in(&field, window, |this, _, event, window, cx| {
            match event {
                TextFieldEvent::Submit(text) => {
                    let text = text.clone();
                    return this.schedule_send(&text, window, cx);
                }
                TextFieldEvent::Cancel => {
                    this.schedule = None;
                    this.focus_editor(window, cx);
                }
                _ => return,
            }
            cx.notify();
        });
        self._subscriptions.push(subscription);
        let focus = field.focus_handle(cx);
        window.focus(&focus, cx);
        self.schedule = Some(field);
        cx.notify();
    }

    /// Schedules the message for the time in the schedule field.
    fn schedule_send(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(send_at) = schedule_time(text, chrono::Local::now()) else {
            return cx.emit(ComposerEvent::Error(
                "Choose a send time in the future.".to_string(),
            ));
        };
        self.schedule = None;
        self.focus_editor(window, cx);
        self.deliver(Some(send_at), cx);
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

    /// Opens the file panel and attaches what the user picks, as the Electron toolbar's Attach
    /// files button does.
    fn pick_attachments(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let paths = paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            this.update(cx, |this, cx| this.add_files(paths, cx)).ok();
        })
        .detach();
    }

    /// Has the sidecar hold the files at `paths`, then shows them with the others. A message
    /// takes 20 files at most, and the sidecar refuses one over the size limit.
    pub fn add_files(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if paths.len() > MAX_ATTACHMENTS {
            return cx.emit(ComposerEvent::Error(
                "You can attach up to 20 files at a time.".to_string(),
            ));
        }
        let request = self
            .bridge
            .request::<Vec<Value>>("fluxmail:native:attachment:add", json!(paths));
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let added = match request.await {
                Ok(added) => added,
                Err(error) => {
                    this.update(cx, |_, cx| cx.emit(ComposerEvent::Error(error.to_string())))
                        .ok();
                    return;
                }
            };
            let kept = this.update(cx, |this, cx| {
                // Counted once the files are added, since more may have come in meanwhile.
                if this.attachments.len() + added.len() > MAX_ATTACHMENTS {
                    release_attachments(&this.bridge, &added);
                    return cx.emit(ComposerEvent::Error(
                        "You can attach up to 20 files to a message.".to_string(),
                    ));
                }
                log::debug!("attached {} files", added.len());
                this.attachments.extend(added.iter().cloned());
                if let Some(reply) = &mut this.reply {
                    reply.attachments_changed = true;
                }
                this.changed(cx);
            });
            // The composer closed while the sidecar read the files.
            if kept.is_err() {
                release_attachments(&bridge, &added);
            }
        })
        .detach();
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
                .hover(|row| row.bg(theme.row_hover))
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
                    button.hover(|button| button.bg(theme.field_strong).text_color(theme.ink))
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
        let send_label = match (self.sending, self.scheduling) {
            (true, true) => "Scheduling...",
            (true, false) => "Sending...",
            (false, _) => "Send",
        };
        let send = div()
            .id("send")
            .h(px(37.))
            .min_w(px(92.))
            .px(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .rounded_l(px(9.))
            .bg(theme.accent)
            .text_color(gpui::white())
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .when(self.sending, |button| button.opacity(0.52))
            .when(!self.sending, |button| {
                button.hover(|button| button.bg(theme.accent_hover))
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
        // More send options, beside Send as in the Electron app.
        let options = div()
            .id("send-options")
            .h(px(37.))
            .w(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_r(px(9.))
            .border_l_1()
            .border_color(rgba(0xffffff40))
            .bg(theme.accent)
            .when(self.sending, |button| button.opacity(0.52))
            .when(!self.sending, |button| {
                button
                    .hover(|button| button.bg(theme.accent_hover))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_schedule(window, cx)
                    }))
            })
            .child(
                svg()
                    .path("icons/chevron-down.svg")
                    .size(px(15.))
                    .text_color(gpui::white()),
            );
        let send = div().flex_none().flex().child(send).child(options);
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
            .child(
                button("attach", "icons/paperclip.svg", false, true)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_attachments(cx))),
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
                    super::secondary_button("cancel-reply", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx)))
                        .child("Cancel"),
                )
                .child(send);
        }
        let status = self.status();
        footer
            .child(send)
            .child(tools)
            .child(div().flex_1())
            .when(self.mode == Mode::Draft && !status.is_empty(), |footer| {
                footer.child(
                    div()
                        .flex_none()
                        .text_size(px(9.))
                        .text_color(theme.muted)
                        .child(status),
                )
            })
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
        // A saved draft in the reading pane has no header: its save status sits in the footer.
        let header = match self.mode {
            Mode::Reply | Mode::Draft => None,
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
        let sender = self.render_sender(cx);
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
            .when(shows_fields || sender.is_some(), |panel| {
                panel.child(
                    div()
                        .flex_none()
                        .px(px(17.))
                        .pt(px(4.))
                        .children(sender)
                        .when(shows_fields, |fields| {
                            fields.child(self.render_recipients(cx))
                        })
                        .when(shows_fields && shows_subject, |fields| {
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
            .children(
                self.link
                    .clone()
                    .map(|link| field_bar("Link address", link, theme)),
            )
            .children(self.schedule.clone().map(|schedule| {
                field_bar("Send at", schedule.clone(), theme).child(
                    super::secondary_button("schedule", theme)
                        .child(
                            svg()
                                .path("icons/clock-3.svg")
                                .size(px(15.))
                                .text_color(theme.ink_soft),
                        )
                        .child("Schedule")
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let text = schedule.read(cx).text().to_string();
                            this.schedule_send(&text, window, cx)
                        })),
                )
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
        let backdrop: Rgba = if theme.dark {
            rgba(0x0000008f)
        } else {
            rgba(0x191b1857)
        };
        // The dialog rises over a backdrop that darkens in, and sinks as it clears. Its message
        // is a web view, which opacity doesn't reach, so the panel moves instead of fading.
        let entity = cx.entity_id().as_u64();
        let name = if self.closing {
            "compose-out"
        } else {
            "compose-in"
        };
        let rise = 20.;
        let closing = self.closing;
        // How far in the dialog is, from 0 to 1, at `delta` through the animation.
        let shown = move |delta: f32| if closing { 1. - delta } else { delta };
        let panel = panel
            .w(width)
            .h(height)
            .rounded(px(17.))
            .shadow_lg()
            .relative()
            .with_animation(
                ElementId::NamedInteger(format!("{name}-panel").into(), entity),
                Animation::new(motion::DURATION).with_easing(motion::easing),
                move |panel, delta| panel.top(px(rise * (1. - shown(delta)))),
            );
        div()
            .id("compose-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_end()
            .justify_end()
            .p(px(24.))
            .child(super::titlebar_drag("compose-titlebar-drag", window, cx))
            .child(panel)
            // A dialog that has closed takes no input while it goes.
            .when(closing, |backdrop| {
                backdrop.child(div().absolute().inset_0().occlude())
            })
            .with_animation(
                ElementId::NamedInteger(name.into(), entity),
                Animation::new(motion::DURATION).with_easing(motion::easing),
                move |element, delta| {
                    element.bg(Rgba {
                        a: backdrop.a * shown(delta),
                        ..backdrop
                    })
                },
            )
            .into_any_element()
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        release_attachments(&self.bridge, &self.attachments);
    }
}

/// The most files a message carries, as in the Electron app.
const MAX_ATTACHMENTS: usize = 20;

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
    timing: &Timing,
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
    timing.apply(&mut input);
    match (reply.kind, timing) {
        (ReplyKind::Forward, _) => ReplyRequest::Forward(input),
        (_, Timing::Now) => ReplyRequest::Send(input),
        _ => ReplyRequest::Schedule(input),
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
/// A labeled field in a bar above the footer, such as the link address or the time to send at.
fn field_bar(label: &'static str, field: Entity<TextField>, theme: Theme) -> gpui::Div {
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
                .child(label),
        )
        .child(div().flex_1().child(field))
}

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
        // From the account the list shows, as Electron's `openCompose` picks it.
        self.open_new_message(self.account.clone(), Seed::New, window, cx);
    }

    /// Opens a new message from a clicked mailto link, from the open conversation's account or
    /// else the account the list shows, as the Electron app's `openMailto` does.
    pub(super) fn open_mailto(
        &mut self,
        mailto: MailtoFields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        log::debug!("opening a mailto link");
        let account_id = self.open_account_id().or_else(|| self.account.clone());
        self.open_new_message(account_id, Seed::Mailto(mailto), window, cx);
    }

    fn open_new_message(
        &mut self,
        account_id: Option<String>,
        seed: Seed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.is_some() {
            return;
        }
        // One still going would cover the new one and take its clicks.
        self.closing_composer = None;
        let Some(bootstrap) = &self.bootstrap else {
            return;
        };
        let Some(account) = account_id
            .and_then(|id| bootstrap.accounts.iter().find(|account| account.id == id))
            .or(bootstrap.accounts.first())
        else {
            return;
        };
        let account_id = account.id.clone();
        let delay = bootstrap.preferences.undo_send_delay_seconds;
        let bridge = self.bridge.clone();
        let theme = self.theme;
        self.menu = None;
        let accounts = bootstrap.accounts.clone();
        let images = self.image_policy();
        let known_senders = self.known_senders.clone();
        let composer = cx.new(|cx| {
            let mut composer = Composer::new(bridge, theme, account_id, delay, seed, window, cx);
            composer.set_image_policy(images);
            composer.load_senders(accounts, None, &known_senders, cx);
            composer
        });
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
            ComposerEvent::Mailto(_) => return,
            ComposerEvent::Error(message) => {
                // A failed save keeps the composer open, and the window with it.
                self.after_composer = None;
                crate::termination::stay(cx);
                self.show_toast(message.clone(), None, cx);
                return;
            }
            ComposerEvent::Closed => log::debug!("composer closed"),
            ComposerEvent::Delivered(delivery) => self.show_delivered(delivery, cx),
        }
        if let Some((composer, _)) = self.composer.take() {
            self.keep_closing(composer, motion::Closing::Dialog, cx);
        }
        window.focus(&self.focus, cx);
        self.load_bootstrap(false, cx);
        self.reload_threads(cx);
        if let Some(then) = self.after_composer.take() {
            then(self, cx);
        }
    }

    /// Runs a demo step on the open composer.
    pub(super) fn demo_compose(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            Step::Compose => return self.open_compose(&super::Compose, window, cx),
            Step::Reply(kind) => return self.open_reply(kind, window, cx),
            Step::UndoSend(index) => return self.demo_undo_send(index, cx),
            Step::DumpDeliveries => return self.dump_deliveries(),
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
            Step::ComposeEval(script) => {
                if let Some(editor) = &mut composer.editor {
                    editor.run(script);
                }
            }
            Step::FocusEditor => composer.focus_editor(window, cx),
            Step::Send => composer.send(&SendMessage, window, cx),
            Step::ScheduleSend(text) if text.is_empty() => {
                let text = default_schedule_time(chrono::Local::now());
                composer.schedule_send(&text, window, cx)
            }
            Step::ScheduleSend(text) => composer.schedule_send(&text, window, cx),
            Step::CloseCompose => composer.close(&CloseComposer, window, cx),
            Step::DiscardCompose => composer.discard(cx),
            Step::DumpCompose => log::info!("composer: {}", composer.demo_summary(cx)),
            Step::Attach(paths) => composer.add_files(paths, cx),
            Step::Sender(index) => composer.demo_choose_sender(index, cx),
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
            &Timing::Now,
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
            &Timing::Delay(10),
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
            &Timing::At("2026-12-11T20:00:00.000Z".into()),
        ) else {
            panic!("a forward goes through the forward request");
        };
        assert_eq!(
            forward["target"],
            json!({ "accountId": "a1", "threadId": "t1" })
        );
        assert_eq!(forward["includeAttachments"], false);
        assert!(forward.get("delaySeconds").is_none());
        assert_eq!(forward["sendAt"], "2026-12-11T20:00:00.000Z");
    }

    #[test]
    fn reads_schedule_times_as_the_electron_picker_does() {
        use chrono::TimeZone as _;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 11, 14, 2, 30)
            .unwrap();
        assert_eq!(default_schedule_time(now), "2026-12-11 15:05");
        let on_the_hour = chrono::Local
            .with_ymd_and_hms(2026, 12, 11, 23, 58, 0)
            .unwrap();
        assert_eq!(default_schedule_time(on_the_hour), "2026-12-12 01:00");
        let later = schedule_time(" 2026-12-11 15:05 ", now).unwrap();
        let expected = chrono::Local
            .with_ymd_and_hms(2026, 12, 11, 15, 5, 0)
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(
            later,
            expected.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        );
        assert!(later.ends_with(".000Z"));
        assert!(schedule_time("2026-12-11 14:00", now).is_none());
        assert!(schedule_time("tomorrow", now).is_none());
    }

    #[test]
    fn delivers_as_the_timing_says() {
        let scheduled = || ScheduledResult {
            schedule_id: "s1".into(),
            send_at: "2026-12-11T20:00:00.000Z".into(),
            draft_id: Some("d1".into()),
        };
        assert!(matches!(
            Timing::new(None, 0).delivery(None),
            Delivery::Sent
        ));
        assert!(matches!(
            Timing::new(None, 10).delivery(Some(scheduled())),
            Delivery::Undo { .. }
        ));
        assert!(matches!(
            Timing::new(Some("x".into()), 10).delivery(Some(scheduled())),
            Delivery::Scheduled { .. }
        ));
    }
}
