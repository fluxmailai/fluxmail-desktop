//! The main window: mailboxes on the left, the thread list in the middle and the reading pane on
//! the right, as in the Electron renderer's `App.tsx`.

use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, Local};
use futures::{FutureExt as _, future::LocalBoxFuture};
use futures::{StreamExt as _, channel::mpsc};
use gpui::{
    AnyElement, App, ClickEvent, Context, DispatchPhase, Entity, FocusHandle, Focusable,
    FontWeight, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PromptLevel, Render, ScrollHandle, ScrollStrategy, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, WindowAppearance, actions, canvas, div, point, prelude::*, px,
    svg, uniform_list,
};
use serde_json::{Value, json};

mod account_filter;
mod account_setup;
mod accounts;
mod actions;
mod compose;
mod composer_motion;
mod delivery;
mod draft;
mod find;
mod labels;
mod menu;
mod panes;
mod preview;
mod reply;
mod row_actions;
mod row_menu;
mod scrollbar;
mod search;
mod selection;
mod settings;
mod sync;
mod toasts;
mod tooltip;
mod updates;

pub use account_setup::{
    CloseAccountSetup, Field as SetupField, KEY_CONTEXT as ACCOUNT_SETUP_KEY_CONTEXT,
};
pub use compose::{CloseComposer, KEY_CONTEXT as COMPOSER_KEY_CONTEXT, ReplyKind, SendMessage};
use compose::{Composer, KnownSenders};
pub use find::FindInConversation;
use menu::Menu;
pub use menu::{CloseMenu, KEY_CONTEXT as MENU_KEY_CONTEXT};
pub use panes::{Panes, ToggleSidebar};
pub use preview::{ClosePreview, KEY_CONTEXT as PREVIEW_KEY_CONTEXT};
use search::Suggestions;
use selection::CheckState;
use settings::Settings;
pub use settings::{CloseSettings, Control, OpenSettings};

use crate::{
    bridge::{AppError, Bridge, Notice},
    demo::Step,
    editor::ImagePolicy,
    model::{Bootstrap, Mailbox, ThreadPage, ThreadSummary, ThreadTarget},
    reader::{InlineImages, ReaderMessage, ReaderOptions, ReaderView},
    system,
    text_field::TextField,
    theme::Theme,
};

actions!(
    fluxmail,
    [
        SelectNext,
        SelectPrevious,
        Archive,
        Trash,
        ToggleStar,
        ToggleRead,
        Refresh,
        Undo,
        FocusSearch,
        Compose,
        Reply,
        ReplyAll,
        Forward
    ]
);

const PAGE_SIZE: u32 = 100;
/// `MAX_IMAGE_RELAY_URLS_PER_REQUEST` in `src/shared/contracts.ts`.
const MAX_RELAY_URLS: usize = 200;
const ROW_HEIGHT: f32 = 88.;
const TITLEBAR_HEIGHT: f32 = 46.;
const TOAST_DURATION: Duration = Duration::from_secs(6);
/// How long a change's toast waits for the mail service before it goes anyway.
const PENDING_TOAST_LIMIT: Duration = Duration::from_secs(30);
/// What an Undo that came too late says.
const UNDO_FAILED: &str = "This change can't be undone.";

/// What a change does to the window once it is done, or once its undo fails.
type AfterChange = Box<dyn FnOnce(&mut MailWindow, &mut Context<MailWindow>)>;
/// How long the previous conversation stays up while the next one loads.
const LOADING_DELAY: Duration = Duration::from_millis(150);

enum Status {
    Starting,
    Ready,
    /// Startup failed. `incompatible` is set when the mail data is from a newer Fluxmail, which
    /// only an update can open.
    Failed {
        message: SharedString,
        incompatible: bool,
    },
}

struct Toast {
    /// Numbers the toasts shown, so the stack fades in a new message in the same place.
    version: u64,
    text: SharedString,
    undo: Option<ToastUndo>,
    /// The conversations whose change the toast's Undo undoes, by key.
    covers: HashSet<String>,
    /// Hides the toast after `TOAST_DURATION`. A toast whose Undo waits for the mail service
    /// starts it once the service answers.
    _dismiss: Task<()>,
}

/// What a toast's Undo undoes.
#[derive(Debug, Clone, PartialEq)]
enum ToastUndo {
    /// A change to mail the mail service is still making, by its number in `action_sequence`.
    /// Pressing Undo now undoes it once the service hands back a token.
    Pending(u64),
    /// The mail service's undo token for a change it has made.
    Ready(String),
}

pub struct MailWindow {
    bridge: Arc<Bridge>,
    focus: FocusHandle,
    status: Status,
    bootstrap: Option<Bootstrap>,
    /// The addresses each account sends from, which composers show from their first frame.
    known_senders: KnownSenders,
    /// A reply or a new message that has closed, kept while it animates out.
    /// The reply goes with the ID of the conversation it was for.
    closing_reply: Option<(Entity<Composer>, Option<String>)>,
    closing_composer: Option<Entity<Composer>>,
    mailbox: Mailbox,
    /// The submitted search, shown instead of the mailbox until it is cleared or a mailbox opens.
    query: Option<String>,
    /// The open label, shown instead of the mailbox until a mailbox opens.
    label: Option<String>,
    /// The account the account picker limits the mail to, or `None` for every account.
    account: Option<String>,
    labels_open: bool,
    search: Entity<TextField>,
    suggestions: Suggestions,
    threads: Vec<ThreadSummary>,
    next_cursor: Option<String>,
    total_count: u32,
    loading_more: bool,
    /// A first page is on its way, so an empty list isn't known to be empty yet.
    loading_list: bool,
    list_generation: u64,
    /// The open row's `ThreadSummary::key`.
    selected: Option<String>,
    /// The open conversation's row as it was when it opened, so actions still reach it once a
    /// background reload takes the row out of the list, as the Electron app keeps
    /// `selectedThread`.
    open_summary: Option<ThreadSummary>,
    /// Counts the lists shown, so an action that finishes after another mailbox or search opens
    /// leaves that list alone.
    list_context: u64,
    /// Conversations checked in the list, by id, apart from the open one.
    checked: HashSet<String>,
    menu: Option<Menu>,
    open_thread: Option<Value>,
    /// The open conversation's `cid:` images, loaded after it opens.
    inline_images: InlineImages,
    thread_generation: u64,
    syncing: bool,
    sync_error: Option<SharedString>,
    toast: Option<Toast>,
    /// Numbers the toasts shown.
    toast_sequence: u64,
    /// How the toasts come and go.
    toast_motion: toasts::ToastMotion,
    /// Numbers the changes to mail, so a change's result updates only its own toast.
    action_sequence: u64,
    /// The changes whose Undo was pressed before the mail service finished them, each undone as
    /// soon as it has.
    undo_requested: HashSet<u64>,
    /// Sent messages' notices, kept apart from `toast` like the Electron app's delivery
    /// notices, oldest first.
    deliveries: Vec<delivery::DeliveryNotice>,
    /// Numbers the notices for messages sent at once.
    delivery_sequence: u64,
    composer: Option<(Entity<Composer>, Subscription)>,
    /// The open conversation's saved draft, under it in the reading pane.
    draft: Option<draft::OpenDraft>,
    /// Where the reading pane goes once the draft has saved.
    after_draft: Option<draft::Then>,
    /// A reply or forward being written under the open conversation.
    reply: Option<reply::OpenReply>,
    /// What runs once the new message has saved and closed, such as quitting.
    after_composer: Option<draft::Then>,
    /// The user's drafts are saved and the window may close.
    leaving: bool,
    /// The Outlook or IMAP setup dialog.
    account_setup: Option<accounts::OpenSetup>,
    /// Waiting for a Google sign-in in the browser.
    connecting: bool,
    /// Why the onboarding screen's last Gmail sign-in failed.
    onboarding_error: Option<SharedString>,
    /// Answers a demo gave for the prompts to come, in order.
    demo_answers: VecDeque<usize>,
    /// What replies to the open conversation answer, once the sidecar has said.
    reply_context: Option<reply::ReplyContext>,
    /// A reply the row menu asked for, which opens once its conversation, named by account and
    /// thread ID, has loaded.
    pending_reply: Option<(ThreadTarget, ReplyKind)>,
    /// The key of the row under the pointer, which shows its action buttons.
    hovered_row: Option<String>,
    /// A draft just sent from the reading pane, which stays closed while it waits out the undo
    /// delay.
    finished_draft: Option<String>,
    /// The drafts of messages sent from this window that wait out their undo delay, by schedule
    /// ID. The reader shows them as messages, as the Electron app shows a pending send.
    pending_sends: Vec<(String, String)>,
    /// A draft whose send was undone, which opens in the reading pane once its conversation has
    /// it and nothing else is being written there.
    reopen_draft: Option<String>,
    /// The conversation load in which the undone draft started opening, so a later load starts
    /// it again.
    reopen_started: Option<u64>,
    /// The IDs of the messages the reader was last given.
    shown_ids: Vec<Value>,
    /// For work that needs the window after a request, such as opening a draft.
    window: gpui::AnyWindowHandle,
    reader: Option<ReaderView>,
    settings: Settings,
    list_scroll: UniformListScrollHandle,
    sidebar_scroll: ScrollHandle,
    theme: Theme,
    window_appearance: WindowAppearance,
    /// Set by a scripted demo to show an appearance without changing the saved preference.
    appearance_override: Option<String>,
    _appearance: Subscription,
    _activation: Subscription,
    /// Tells the app's termination handler whether quitting has to save first, and sends the
    /// reader its header. It follows every change, since a hidden window doesn't render.
    _observe_self: Subscription,
    /// Whether the open mailbox is syncing on its own, outside the app-wide sync.
    view_syncing: bool,
    /// The find bar, while find in the conversation is open.
    find: Option<find::FindBar>,
    /// A PDF or image attachment shown in a dialog over the window.
    preview: Option<preview::AttachmentPreview>,
    /// Images from closed previews, which leave GPUI's texture atlas on the next frame.
    released_preview_images: Vec<std::sync::Arc<gpui::RenderImage>>,
    /// The panes' widths and which are hidden.
    panes: panes::PaneLayout,
    /// The file the layout saves to.
    panes_file: Option<Arc<panes::LayoutFile>>,
    /// The pane whose edge is being dragged.
    pane_drag: Option<panes::PaneDrag>,
    update_status: updates::UpdateStatus,
    /// Loads the conversations around the open one, replaced whenever either changes.
    prefetch: Task<()>,
    _search: Subscription,
    _tasks: Vec<Task<()>>,
}

impl MailWindow {
    pub fn new(
        bridge: Arc<Bridge>,
        notices: mpsc::UnboundedReceiver<Notice>,
        demo: Option<Vec<Step>>,
        panes: Panes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let theme = Theme::resolve("system", window.appearance());
        let (reader, reader_messages) = match ReaderView::new(window, cx) {
            Ok((reader, messages)) => {
                reader.view.set_background(theme.reader_background(), cx);
                (Some(reader), Some(messages))
            }
            Err(error) => {
                log::error!("{error:#}");
                (None, None)
            }
        };
        // The close button waits for the drafts to save, as the Electron app's window does.
        let entity = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            entity
                .update(cx, |this, cx| this.may_close(cx))
                .unwrap_or(true)
        });
        let mut tasks = vec![cx.spawn_in(window, async move |this, cx| {
            let mut notices = notices;
            while let Some(notice) = notices.next().await {
                let handled = match notice {
                    Notice::Notification { title, body } => cx
                        .update(|window, _| {
                            system::show_new_mail(window.is_window_active(), &title, &body)
                        })
                        .is_ok(),
                    notice => this
                        .update(cx, |this, cx| this.handle_notice(notice, cx))
                        .is_ok(),
                };
                if !handled {
                    break;
                }
            }
        })];
        if let Some(mut messages) = reader_messages {
            tasks.push(cx.spawn_in(window, async move |this, cx| {
                while let Some(message) = messages.next().await {
                    let handled = match message {
                        // Dispatched from the window, not inside `this.update`, because the
                        // shortcut's handler updates this view.
                        ReaderMessage::Key(key) => match key.keystroke() {
                            Some(keystroke) => cx
                                .update(|window, cx| {
                                    window.dispatch_keystroke(keystroke, cx);
                                })
                                .is_ok(),
                            None => true,
                        },
                        message => this
                            .update(cx, |this, cx| this.handle_reader_message(message, cx))
                            .is_ok(),
                    };
                    if !handled {
                        break;
                    }
                }
            }));
        }
        if let Some(steps) = demo {
            tasks.push(Self::run_demo(steps, window, cx));
        }
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            this.apply_theme(window, cx);
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            this.window_focus_changed(window.is_window_active(), cx);
        });
        let search = cx.new(|cx| {
            TextField::new(theme, cx)
                .placeholder("Search mail")
                .icon("icons/search.svg")
                .hint("⌘K")
        });
        let search_events = cx.subscribe_in(&search, window, |this, _, event, window, cx| {
            this.search_event(event, window, cx)
        });
        let settings = Settings::new(theme, window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            bridge,
            focus,
            status: Status::Starting,
            bootstrap: None,
            known_senders: KnownSenders::default(),
            closing_reply: None,
            closing_composer: None,
            mailbox: Mailbox::Inbox,
            query: None,
            label: None,
            account: None,
            labels_open: false,
            search,
            suggestions: Suggestions::default(),
            threads: Vec::new(),
            next_cursor: None,
            total_count: 0,
            loading_more: false,
            loading_list: false,
            list_generation: 0,
            selected: None,
            open_summary: None,
            list_context: 0,
            checked: HashSet::new(),
            menu: None,
            open_thread: None,
            inline_images: InlineImages::new(),
            thread_generation: 0,
            syncing: false,
            sync_error: None,
            toast: None,
            toast_sequence: 0,
            toast_motion: Default::default(),
            action_sequence: 0,
            undo_requested: HashSet::new(),
            deliveries: Vec::new(),
            delivery_sequence: 0,
            composer: None,
            draft: None,
            after_draft: None,
            reply: None,
            after_composer: None,
            leaving: false,
            account_setup: None,
            connecting: false,
            onboarding_error: None,
            demo_answers: VecDeque::new(),
            reply_context: None,
            pending_reply: None,
            hovered_row: None,
            finished_draft: None,
            pending_sends: Vec::new(),
            reopen_draft: None,
            reopen_started: None,
            shown_ids: Vec::new(),
            window: window.window_handle(),
            reader,
            settings,
            list_scroll: UniformListScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            theme,
            window_appearance: window.appearance(),
            appearance_override: None,
            _appearance: appearance,
            _activation: activation,
            _observe_self: cx.observe_self(|this, _| {
                crate::termination::set_unsaved(
                    this.composer.is_some() || this.draft.is_some() || this.reply.is_some(),
                );
                // After each change rather than at the next frame, which a hidden window can put
                // off.
                this.sync_reader_header();
            }),
            view_syncing: false,
            find: None,
            preview: None,
            released_preview_images: Vec::new(),
            update_status: Default::default(),
            prefetch: Task::ready(()),
            panes: panes.layout,
            panes_file: panes.file,
            pane_drag: None,
            _search: search_events,
            _tasks: tasks,
        }
    }

    fn appearance_preference(&self) -> &str {
        if let Some(appearance) = &self.appearance_override {
            return appearance;
        }
        self.bootstrap
            .as_ref()
            .map(|bootstrap| bootstrap.preferences.appearance.as_str())
            .unwrap_or("system")
    }

    /// What the reader needs from the theme and settings. Before the bootstrap arrives, remote
    /// images stay blocked.
    fn reader_options(&self) -> ReaderOptions {
        let images = self.image_policy();
        ReaderOptions {
            dark_mode: self.theme.dark,
            block_remote_images: images.block_remote_images,
            image_relay: images.image_relay,
            image_relay_available: images.image_relay_available,
        }
    }

    /// The image settings, which the reader and the composer's quoted message follow.
    fn image_policy(&self) -> ImagePolicy {
        let bootstrap = self.bootstrap.as_ref();
        ImagePolicy {
            block_remote_images: bootstrap.is_none_or(|b| b.preferences.block_remote_images),
            image_relay: bootstrap.is_none_or(|b| b.preferences.image_relay),
            image_relay_available: bootstrap.is_some_and(|b| b.license.can_use_private_image_relay),
        }
    }

    /// The open composers: the new message, the reading pane's draft and its reply.
    fn composers(&self) -> impl Iterator<Item = &Entity<Composer>> {
        self.composer
            .as_ref()
            .map(|(composer, _)| composer)
            .into_iter()
            .chain(self.draft.as_ref().map(|draft| &draft.composer))
            .chain(self.reply.as_ref().map(|reply| &reply.composer))
    }

    fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_appearance = window.appearance();
        self.update_theme(cx);
    }

    /// Resolves the theme from the saved preference and the window's last known appearance.
    fn update_theme(&mut self, cx: &mut Context<Self>) {
        let theme = Theme::resolve(self.appearance_preference(), self.window_appearance);
        if theme.dark != self.theme.dark
            && let Some(reader) = &mut self.reader
        {
            reader.view.set_background(theme.reader_background(), cx);
            reader.set_dark_mode(theme.dark);
        }
        self.theme = theme;
        self.update_preview_theme(cx);
        self.search
            .update(cx, |search, cx| search.set_theme(theme, cx));
        self.settings.set_theme(theme, cx);
        for composer in self.composers().cloned().collect::<Vec<_>>() {
            composer.update(cx, |composer, cx| composer.set_theme(theme, cx));
        }
        if let Some(setup) = &self.account_setup {
            setup
                .dialog
                .update(cx, |dialog, cx| dialog.set_theme(theme, cx));
        }
        cx.notify();
    }

    /// Asks a question in a sheet over the window, or takes the answer a demo gave for it.
    /// Resolves to the index of the answer chosen, or `None` if the sheet went away.
    fn ask(
        &mut self,
        message: &str,
        answers: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LocalBoxFuture<'static, Option<usize>> {
        if let Some(answer) = self.demo_answers.pop_front() {
            log::debug!(
                "prompt {message:?} answered {:?} by the demo",
                answers.get(answer)
            );
            return futures::future::ready(Some(answer)).boxed_local();
        }
        let answer = window.prompt(PromptLevel::Warning, message, None, answers, cx);
        async move { answer.await.ok() }.boxed_local()
    }

    /// Shows the unread count on the Dock icon when that setting is on, as Electron does.
    fn update_dock_badge(&self) {
        let count = self
            .bootstrap
            .as_ref()
            .filter(|bootstrap| bootstrap.preferences.dock_badge)
            .map(|bootstrap| bootstrap.unread_count);
        system::set_dock_badge(count);
        log::debug!("dock badge: {:?}", system::dock_badge());
    }

    /// Runs a scripted demo once the first page of threads is in. See `demo.rs`.
    fn run_demo(steps: Vec<Step>, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                // A failed start runs the demo too, on the error screen, where steps that need
                // the inbox do nothing and the demo still ends.
                match this.update(cx, |this, _| {
                    !this.threads.is_empty() || matches!(this.status, Status::Failed { .. })
                }) {
                    Ok(true) => break,
                    Ok(false) => continue,
                    Err(_) => return,
                }
            }
            for step in steps {
                log::debug!("demo step {step:?}");
                if let Step::Wait(duration) = step {
                    cx.background_executor().timer(duration).await;
                    continue;
                }
                if let Step::Click(x, y) | Step::DoubleClick(x, y) | Step::Point(x, y) = step {
                    draw_now(cx);
                    let Ok(Some((window, height))) = this.update_in(cx, |this, window, _| {
                        let ns_window = this.reader.as_ref()?.ns_window()?;
                        Some((ns_window, f64::from(window.viewport_size().height)))
                    }) else {
                        return;
                    };
                    // SAFETY: `window` is the live window this view is in, on the main thread.
                    unsafe {
                        if let Step::Click(..) | Step::DoubleClick(..) = step {
                            let clicks = if matches!(step, Step::DoubleClick(..)) {
                                2
                            } else {
                                1
                            };
                            crate::native_events::click(&window, x, y, height, clicks);
                        } else {
                            crate::native_events::point(&window, x, y, height);
                        }
                    }
                    draw_now(cx);
                    continue;
                }
                if let Step::Drag(x, y, to_x, to_y) = step {
                    use crate::native_events::DragPhase;
                    const MOVES: u32 = 30;
                    for index in 0..=MOVES + 1 {
                        draw_now(cx);
                        let Ok(Some((window, height))) = this.update_in(cx, |this, window, _| {
                            let ns_window = this.reader.as_ref()?.ns_window()?;
                            Some((ns_window, f64::from(window.viewport_size().height)))
                        }) else {
                            return;
                        };
                        let (phase, done) = match index {
                            0 => (DragPhase::Down, 0.),
                            index if index > MOVES => (DragPhase::Up, 1.),
                            index => (DragPhase::Move, f64::from(index) / f64::from(MOVES)),
                        };
                        // SAFETY: `window` is the live window this view is in, on the main thread.
                        unsafe {
                            crate::native_events::drag(
                                &window,
                                phase,
                                x + (to_x - x) * done,
                                y + (to_y - y) * done,
                                height,
                            );
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(30))
                            .await;
                    }
                    draw_now(cx);
                    continue;
                }
                if let Step::Press(letters) | Step::Shortcut(letters) = &step {
                    let command = matches!(step, Step::Shortcut(_));
                    let Ok(Some(window)) = this.update(cx, |this, _| {
                        let reader = this.reader.as_ref()?;
                        reader.log_first_responder();
                        reader.ns_window()
                    }) else {
                        return;
                    };
                    // Sent outside `this.update`, since GPUI handles the events on this view.
                    for letter in letters.chars() {
                        // SAFETY: `window` is the live window this view is in, on the main thread.
                        let pressed = if command {
                            unsafe { crate::native_events::choose_menu_shortcut(&window, letter) }
                        } else {
                            unsafe { crate::native_events::press(&window, letter) }
                        };
                        if !pressed {
                            log::warn!("the demo can't press {letter:?}");
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(120))
                            .await;
                    }
                    continue;
                }
                // One key per frame, so a field that a key focuses can take the next one.
                if let Step::Keys(keys) = step {
                    for key in keys {
                        // From the window, not inside `this.update`: the key's handler updates
                        // this view itself.
                        let pressed = cx.update(|window, cx| {
                            window.dispatch_keystroke(key, cx);
                        });
                        if pressed.is_err() {
                            return;
                        }
                        draw_now(cx);
                        cx.background_executor()
                            .timer(Duration::from_millis(120))
                            .await;
                    }
                    continue;
                }
                let ran = this.update_in(cx, |this, window, cx| match step {
                    Step::Wait(_)
                    | Step::Keys(_)
                    | Step::Press(_)
                    | Step::Shortcut(_)
                    | Step::Click(..)
                    | Step::DoubleClick(..)
                    | Step::Point(..)
                    | Step::Drag(..) => {}
                    Step::OpenSettings => this.open_settings(&OpenSettings, window, cx),
                    Step::Setting(control, value) => this.change_setting(control, value, cx),
                    Step::License(key) => this.demo_license(&key, window, cx),
                    Step::ScrollSettings(offset) => this.demo_scroll_settings(offset, cx),
                    Step::Save(index) => {
                        if let Some((message, attachment)) = this.demo_attachment(index) {
                            this.save_attachment(&message, &attachment, cx);
                        }
                    }
                    Step::Preview(index) => {
                        if let Some((message, attachment)) = this.demo_attachment(index) {
                            this.preview_attachment(&message, &attachment, window, cx);
                        }
                    }
                    Step::SaveTo(index, path) => {
                        if let Some((request, _)) =
                            this.demo_attachment(index)
                                .and_then(|(message, attachment)| {
                                    this.attachment_request(&message, &attachment)
                                })
                        {
                            this.write_attachment(request, &path, cx);
                        }
                    }
                    Step::DumpReader => {
                        if let Some(reader) = &mut this.reader {
                            reader.run("window.fluxmailReader.describe();".to_string());
                        }
                    }
                    Step::ReaderEval(script) => {
                        if let Some(reader) = &mut this.reader {
                            reader.run(script);
                        }
                    }
                    Step::Clipboard(text) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    }
                    Step::DumpClipboard => {
                        let text = cx.read_from_clipboard().and_then(|item| item.text());
                        log::info!("demo: clipboard {text:?}");
                    }
                    Step::KillReader => {
                        if let Some(reader) = &this.reader {
                            reader.kill_content_process();
                        }
                    }
                    Step::FocusReader => {
                        if let Some(reader) = &this.reader {
                            let focus = reader.view.focus_handle(cx);
                            window.focus(&focus, cx);
                        }
                    }
                    Step::Open(index) => this.select_index(index, cx),
                    Step::Next => this.select_next(&SelectNext, window, cx),
                    Step::Previous => this.select_previous(&SelectPrevious, window, cx),
                    Step::Archive => this.archive(&Archive, window, cx),
                    Step::Trash => this.trash(&Trash, window, cx),
                    Step::Star => this.toggle_star(&ToggleStar, window, cx),
                    Step::Read => this.toggle_read(&ToggleRead, window, cx),
                    Step::Undo => this.undo(&Undo, window, cx),
                    Step::Mailbox(mailbox) => this.open_mailbox(mailbox, cx),
                    Step::Label(label) => this.open_label(label, cx),
                    // Searches for the text as typed, even where Enter would insert a suggestion.
                    Step::Search(text) => {
                        this.search.update(cx, |search, cx| {
                            search.focus_all(window, cx);
                            search.set_text(&text, window, cx);
                        });
                        this.submit_search(&text, cx);
                    }
                    Step::Appearance(appearance) => {
                        this.appearance_override = Some(appearance);
                        this.apply_theme(window, cx);
                    }
                    Step::Check(index) => this.toggle_checked(index, cx),
                    Step::CheckAll => this.toggle_check_all(cx),
                    step @ (Step::Connect(_)
                    | Step::ReconnectAccount(_)
                    | Step::RemoveAccount(_)
                    | Step::SetupField(..)
                    | Step::SetupClick(_)
                    | Step::DumpAccounts) => this.demo_accounts(step, window, cx),
                    Step::Answer(answer) => this.demo_answers.push_back(answer),
                    step @ (Step::Compose
                    | Step::Reply(_)
                    | Step::ComposeField(..)
                    | Step::ComposeBody(_)
                    | Step::ComposeEval(_)
                    | Step::FocusEditor
                    | Step::Send
                    | Step::CloseCompose
                    | Step::DiscardCompose
                    | Step::Attach(_)
                    | Step::DumpCompose
                    | Step::UndoSend(_)
                    | Step::DumpDeliveries
                    | Step::ScheduleSend(_)
                    | Step::Sender(_)) => this.demo_compose(step, window, cx),
                    Step::Notify(title, body) => {
                        system::show_new_mail(window.is_window_active(), &title, &body)
                    }
                    Step::Quit => crate::termination::leave(cx),
                    Step::Terminate => crate::termination::terminate(),
                    Step::Restart => crate::termination::restart(cx),
                    Step::Hover(row) => {
                        this.hovered_row = this.threads.get(row).map(ThreadSummary::key);
                        cx.notify();
                    }
                    Step::RowMenu(row) => {
                        this.open_row_menu(row, point(px(320.), px(200.)), window, cx)
                    }
                    Step::FocusWindow(focused) => this.window_focus_changed(focused, cx),
                    Step::CheckForUpdates => this.check_for_updates(cx),
                    Step::InstallUpdate => this.install_update(cx),
                    Step::DumpList => log::info!("list: {}", this.describe_list()),
                    Step::DumpMenu => match this.describe_menu() {
                        Some(menu) => log::info!("menu: {menu}"),
                        None => log::info!("no menu is open"),
                    },
                    Step::PickMenu(label) => {
                        if !this.pick_menu_item(&label, window, cx) {
                            log::error!("the menu has no {label:?}");
                        }
                    }
                    Step::CloseWindow => {
                        if this.may_close(cx) {
                            log::debug!("the window closes");
                            cx.quit();
                        }
                    }
                    Step::DumpThread => {
                        let messages = this
                            .open_thread
                            .as_ref()
                            .and_then(|thread| thread["messages"].as_array());
                        for message in messages.into_iter().flatten() {
                            // Whether the reader was given it when it last drew.
                            let shown = this.shown_ids.contains(&message["id"]);
                            log::info!(
                                "message {}: {:?} from {}, to {}, draft {}, shown {shown}",
                                message["id"],
                                message["subject"].as_str().unwrap_or_default(),
                                message["from"]["email"],
                                message["to"],
                                message["flags"]["draft"],
                            );
                        }
                        log::info!("draft open in the reading pane: {}", this.draft.is_some());
                    }
                });
                if ran.is_err() {
                    return;
                }
            }
        })
    }

    fn handle_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        match notice {
            Notice::Ready => {
                self.load_bootstrap(true, cx);
                self.load_update_status(cx);
            }
            Notice::Event(event) => match event.get("type").and_then(Value::as_str) {
                Some("cache-changed") => {
                    self.load_bootstrap(false, cx);
                    self.refresh_threads(cx);
                }
                Some("accounts-changed") | Some("license-changed") => {
                    self.load_bootstrap(false, cx)
                }
                Some("update-status") => match serde_json::from_value(event["status"].clone()) {
                    Ok(status) => self.set_update_status(status, cx),
                    Err(error) => log::warn!("an update status didn't parse: {error}"),
                },
                Some("view-sync-status") => {
                    self.view_syncing = event["syncing"] == true;
                    cx.notify();
                }
                Some("sync-status") => {
                    let state = event.get("state");
                    let status = state.and_then(|state| state.get("status")?.as_str());
                    log::debug!("sync status: {}", status.unwrap_or("unknown"));
                    self.syncing = status == Some("syncing");
                    self.sync_error = match status {
                        Some("error") | Some("offline") => state
                            .and_then(|state| state.get("error")?.as_str())
                            .map(|message| message.to_string().into()),
                        _ => None,
                    };
                    cx.notify();
                }
                _ => {}
            },
            // Handled before it gets here, where the window's focus is known.
            Notice::Notification { .. } => {}
            Notice::Fatal(message) => {
                log::warn!("the mail service failed: {message}");
                self.status = Status::Failed {
                    message: message.into(),
                    incompatible: false,
                };
                cx.notify();
            }
            Notice::Exited => {
                if !matches!(self.status, Status::Failed { .. }) {
                    log::warn!("the mail service stopped");
                    self.status = Status::Failed {
                        message: "Fluxmail's mail service stopped.".into(),
                        incompatible: false,
                    };
                }
                cx.notify();
            }
        }
    }

    fn handle_reader_message(&mut self, message: ReaderMessage, cx: &mut Context<Self>) {
        match message {
            ReaderMessage::Loaded => {
                log::info!("the reader page loaded");
                let options = self.reader_options();
                if let Some(reader) = &mut self.reader
                    && !reader.set_loaded()
                {
                    // A reloaded page is blank and light, so bring back the theme, the open
                    // conversation as the reader shows it, and its header.
                    reader.reloaded();
                    reader.set_dark_mode(options.dark_mode);
                    self.show_open_thread();
                    self.sync_reader_header();
                    self.restore_find(cx);
                }
            }
            ReaderMessage::Ready => log::info!("the reader showed a conversation"),
            ReaderMessage::Error { message } => log::warn!("the reader failed: {message}"),
            ReaderMessage::Log { text } => log::info!("reader: {text}"),
            ReaderMessage::Find { total, active } => self.find_counted(total, active, cx),
            ReaderMessage::Key(_) => {}
            ReaderMessage::RemoveLabel { label } => self.remove_chip_label(label, cx),
            ReaderMessage::Save {
                message_id,
                attachment_id,
            } => self.save_attachment(&message_id, &attachment_id, cx),
            // The PDF view needs the window, which is busy with the page's message.
            ReaderMessage::Preview {
                message_id,
                attachment_id,
            } => {
                let (handle, entity) = (self.window, cx.entity());
                cx.defer(move |cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            entity.update(cx, |this, cx| {
                                this.preview_attachment(&message_id, &attachment_id, window, cx)
                            })
                        })
                        .ok();
                });
            }
            // The reloaded page posts `Loaded`, which shows the open conversation again.
            ReaderMessage::Ended => {
                if let Some(reader) = &mut self.reader {
                    reader.content_process_ended();
                }
            }
            ReaderMessage::Proxy { request_id, urls } => {
                let Some(page) = self.reader.as_ref().map(|reader| reader.page()) else {
                    return;
                };
                let request = sign_relay_urls(&self.bridge, &urls);
                cx.spawn(async move |this, cx| {
                    let result = request.await;
                    this.update(cx, |this, cx| {
                        let relay_urls = match &result {
                            Ok(relay_urls) => Some(relay_urls),
                            Err(error) => {
                                this.show_toast(error.to_string(), None, cx);
                                None
                            }
                        };
                        if let Some(reader) = &mut this.reader {
                            reader.relayed(page, request_id, relay_urls);
                        }
                    })
                    .ok();
                })
                .detach();
            }
            ReaderMessage::Link { url } => {
                if let Some(reader) = &mut self.reader {
                    reader.open_link(&url);
                }
            }
            // The composer needs the window, which is busy with the page's message.
            ReaderMessage::Mailto(mailto) => {
                let (handle, entity) = (self.window, cx.entity());
                cx.defer(move |cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            entity.update(cx, |this, cx| this.open_mailto(mailto, window, cx))
                        })
                        .ok();
                });
            }
            // The service checks that the link is a web or email address before opening it.
            ReaderMessage::Open { url } => {
                let request = self
                    .bridge
                    .request::<Value>("fluxmail:system:open-external", json!(url));
                cx.spawn(async move |this, cx| {
                    if let Err(error) = request.await {
                        this.update(cx, |this, cx| this.show_toast(error.to_string(), None, cx))
                            .ok();
                    }
                })
                .detach();
            }
        }
    }

    fn load_bootstrap(&mut self, first: bool, cx: &mut Context<Self>) {
        let request = self
            .bridge
            .request::<Bootstrap>("fluxmail:bootstrap", Value::Null);
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| match result {
                Ok(bootstrap) => {
                    let before = this.reader_options();
                    this.known_senders
                        .prefetch(&this.bridge, &bootstrap.accounts, cx);
                    this.bootstrap = Some(bootstrap);
                    this.close_removed_accounts(cx);
                    // The first bootstrap loads the list below.
                    if this.forget_removed_account() && !first {
                        this.start_list(cx);
                    }
                    this.status = Status::Ready;
                    // The saved appearance and image settings arrive with the bootstrap.
                    this.update_theme(cx);
                    this.update_dock_badge();
                    let options = this.reader_options();
                    if options != before {
                        this.show_open_thread();
                    }
                    let images = this.image_policy();
                    for composer in this.composers().cloned().collect::<Vec<_>>() {
                        composer.update(cx, |composer, _| composer.set_image_policy(images));
                    }
                    if first {
                        this.reload_threads(cx);
                    }
                    cx.notify();
                }
                Err(error) if first => {
                    log::warn!("Fluxmail could not start: {error:#}");
                    let incompatible = error
                        .downcast_ref::<AppError>()
                        .is_some_and(|error| error.code.as_deref() == Some("incompatible_store"));
                    this.status = Status::Failed {
                        message: error.to_string().into(),
                        incompatible,
                    };
                    cx.notify();
                }
                Err(error) => log::warn!("could not refresh the mailbox counts: {error:#}"),
            })
            .ok();
        })
        .detach();
    }

    /// The view the list shows: the mailbox or label, or `search` while a search is open.
    fn view(&self) -> &'static str {
        if self.query.is_some() {
            "search"
        } else if self.label.is_some() {
            "label"
        } else {
            self.mailbox.view()
        }
    }

    /// The list's title: the mailbox's, the label, or Search.
    fn list_title(&self) -> SharedString {
        match (&self.query, &self.label) {
            (Some(_), _) => "Search".into(),
            (None, Some(label)) => label.clone().into(),
            (None, None) => self.mailbox.title().into(),
        }
    }

    fn list_params(&self, cursor: Option<&str>) -> Value {
        let mut params = json!({ "view": self.view(), "pageSize": PAGE_SIZE });
        if let Some(query) = &self.query {
            params["query"] = json!(query);
        } else if let Some(label) = &self.label {
            params["label"] = json!(label);
        }
        if let Some(account) = &self.account {
            params["accountIds"] = json!([account]);
        }
        if let Some(cursor) = cursor {
            params["cursor"] = json!(cursor);
        }
        params
    }

    /// Loads the open mailbox again from the top, as many rows as are shown now, so a background
    /// reload doesn't shrink a scrolled list. Closes the open conversation if it left the list.
    fn reload_threads(&mut self, cx: &mut Context<Self>) {
        self.load_threads(false, false, cx);
    }

    /// Reloads the list as [`Self::reload_threads`] does but keeps the open conversation when it
    /// leaves the list, as the Electron app's `preserveSelection` does after a change from
    /// elsewhere, an undo, or a message leaving its undo delay. A scheduled message opened from
    /// Scheduled stays open as a draft this way.
    fn refresh_threads(&mut self, cx: &mut Context<Self>) {
        self.load_threads(false, true, cx);
    }

    /// `opened` is true when the list was just opened. Its first page then asks the mail provider
    /// for a search, or has the service sync any other list but Inbox in the background, as
    /// [`sync::first_page_request`] says, and only that page loads. Later pages and reloads read
    /// what the service keeps.
    fn load_threads(&mut self, opened: bool, keep_open: bool, cx: &mut Context<Self>) {
        self.list_generation += 1;
        self.loading_list = true;
        let generation = self.list_generation;
        // A list just opened shows its first page at once, as the Electron app's first load
        // does, and loads more as it scrolls. Asking for a later page here would wait for the
        // background sync the first one started. A reload asks for as many rows as are shown.
        let wanted = if opened {
            0
        } else {
            self.threads.len().max(PAGE_SIZE as usize)
        };
        let (mut channel, first) = sync::first_page_request(self.list_params(None), opened);
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let mut params = first;
            let mut threads: Vec<ThreadSummary> = Vec::new();
            let mut known = std::collections::HashSet::new();
            let result = loop {
                // Always a full page, as the Electron app asks: the service keeps the size of
                // the last list request for its background sync of this view.
                params["pageSize"] = json!(PAGE_SIZE);
                let page = match bridge.request::<ThreadPage>(channel, params.clone()).await {
                    Ok(page) => page,
                    Err(error) => break Err(error),
                };
                threads.extend(
                    page.items
                        .into_iter()
                        .filter(|thread| known.insert(thread.key())),
                );
                channel = "fluxmail:mail:list";
                match page.next_cursor {
                    Some(cursor) if threads.len() < wanted => params["cursor"] = json!(cursor),
                    next_cursor => break Ok((next_cursor, page.total_count)),
                }
            };
            this.update(cx, |this, cx| {
                if generation != this.list_generation {
                    return;
                }
                this.loading_list = false;
                match result {
                    Ok((next_cursor, total_count)) => {
                        this.threads = threads;
                        log::debug!("list loaded: {} conversations", this.threads.len());
                        this.prune_checked();
                        this.schedule_prefetch(cx);
                        // As in the Electron app, the row menu closes when its row leaves the list.
                        if let Some(row) = this.menu_row()
                            && !this.threads.iter().any(|thread| thread.key() == row)
                        {
                            this.menu = None;
                        }
                        this.next_cursor = next_cursor;
                        this.total_count = total_count;
                        if !keep_open && this.selected.is_some() && this.selected_index().is_none()
                        {
                            this.close_thread(cx);
                        }
                        this.refresh_open_thread(cx);
                    }
                    Err(error) => this.show_toast(error.to_string(), None, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fetches the open conversation again when its row changed in a reload, as when a reply
    /// arrives or a sent reply starts its undo delay, and shows it if the messages the reader
    /// shows changed. Unlike opening it, this marks nothing read and leaves the draft or reply
    /// being written alone.
    fn refresh_open_thread(&mut self, cx: &mut Context<Self>) {
        let (Some(open), Some(_)) = (&self.open_summary, &self.open_thread) else {
            return;
        };
        let Some(row) = self.threads.iter().find(|row| row.key() == open.key()) else {
            return;
        };
        let state = |row: &ThreadSummary| {
            (
                row.message_count,
                row.date.clone(),
                row.snippet.clone(),
                draft::pending_send(row).map(str::to_string),
            )
        };
        if state(row) == state(open) {
            return;
        }
        let row = row.clone();
        let request = self
            .bridge
            .request::<Value>("fluxmail:mail:thread", json!(ThreadTarget::of(&row)));
        self.open_summary = Some(row);
        self.thread_generation += 1;
        let generation = self.thread_generation;
        cx.spawn(async move |this, cx| {
            let thread = match request.await {
                Ok(thread) => thread,
                Err(error) => return log::warn!("the open conversation didn't reload: {error:#}"),
            };
            this.update(cx, |this, cx| {
                if generation != this.thread_generation {
                    return;
                }
                // A saved draft changes the row too, and redrawing the reader would lose its
                // scroll position while a reply is being written. A reply in its undo delay is
                // shown, so it counts. This compares with what the reader was last given, since
                // a later reload can replace this one's update.
                let changed = this.shows_other_messages(&thread);
                this.open_thread = Some(thread);
                if changed {
                    log::debug!("the open conversation changed; showing it again");
                    this.inline_images.clear();
                    this.show_open_thread();
                    this.load_inline_images(generation, cx);
                    this.load_reply_options(generation, cx);
                }
                this.reopen_undone_draft(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        let Some(cursor) = self.next_cursor.clone() else {
            return;
        };
        if self.loading_more {
            return;
        }
        self.loading_more = true;
        let generation = self.list_generation;
        let request = self
            .bridge
            .request::<ThreadPage>("fluxmail:mail:list", self.list_params(Some(&cursor)));
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                this.loading_more = false;
                if generation != this.list_generation {
                    return;
                }
                if let Ok(page) = result {
                    let known: std::collections::HashSet<_> =
                        this.threads.iter().map(|thread| thread.key()).collect();
                    this.threads.extend(
                        page.items
                            .into_iter()
                            .filter(|thread| !known.contains(&thread.key())),
                    );
                    this.next_cursor = page.next_cursor;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_mailbox(&mut self, mailbox: Mailbox, cx: &mut Context<Self>) {
        if self.mailbox == mailbox && self.query.is_none() && self.label.is_none() {
            return;
        }
        self.show_new_list(mailbox, None, None, cx);
    }

    /// Runs the search in the field, or goes back to the mailbox when the field is empty.
    fn submit_search(&mut self, text: &str, cx: &mut Context<Self>) {
        let query = Some(text.trim()).filter(|query| !query.is_empty());
        if query.map(str::to_string) == self.query {
            return;
        }
        let (mailbox, label) = (self.mailbox, self.label.clone());
        self.show_new_list(mailbox, label, query.map(str::to_string), cx);
    }

    /// Shows a mailbox, a label or a search results list. The open draft saves, or the unsent
    /// reply is dropped, first. Until then nothing changes, so a kept reply or a failed save
    /// leaves the list, and the mailbox its actions go by, as they were.
    fn show_new_list(
        &mut self,
        mailbox: Mailbox,
        label: Option<String>,
        query: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (later_label, later_query) = (label.clone(), query.clone());
        if self.wait_to_leave(
            move |this, cx| this.show_new_list(mailbox, later_label, later_query, cx),
            cx,
        ) {
            return;
        }
        let search = query.is_some();
        if !search {
            self.search.update(cx, |search, cx| search.clear(cx));
        }
        self.mailbox = mailbox;
        self.label = label;
        self.query = query;
        self.start_list(cx);
    }

    /// Empties the list, closes the open conversation and loads the list from the top for the
    /// mailbox, label or search and the account now chosen. A search asks the mail provider again.
    fn start_list(&mut self, cx: &mut Context<Self>) {
        self.threads.clear();
        self.list_context += 1;
        self.checked.clear();
        self.next_cursor = None;
        self.total_count = 0;
        self.close_thread(cx);
        self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.load_threads(true, false, cx);
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.focus_all(window, cx));
        self.open_suggestions(cx);
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.threads
            .iter()
            .position(|thread| &thread.key() == selected)
    }

    /// Whether the reader would show other messages of `thread` than it was last given.
    fn shows_other_messages(&self, thread: &Value) -> bool {
        self.shown_ids != draft::shown_message_ids(thread, &self.pending_send_drafts())
    }

    /// Renders the open conversation again if the messages the reader would show changed, as
    /// when a message leaves its undo delay without the list changing.
    fn show_open_thread_if_changed(&mut self) {
        if self
            .open_thread
            .as_ref()
            .is_some_and(|thread| self.shows_other_messages(thread))
        {
            self.show_open_thread();
        }
    }

    /// Renders the open conversation again, after its images or the reader's settings change.
    fn show_open_thread(&mut self) {
        let options = self.reader_options();
        let Some(thread) = &self.open_thread else {
            return;
        };
        let pending_sends = self.pending_send_drafts();
        let thread = draft::without_drafts(thread, &pending_sends);
        let shown_ids = draft::shown_message_ids(&thread, &pending_sends);
        log::debug!("the reader shows {shown_ids:?}");
        self.shown_ids = shown_ids;
        // With the conversation, rather than at the next frame, which a hidden window can put
        // off for a while.
        self.sync_reader_header();
        if let Some(reader) = &mut self.reader {
            reader.show(&thread, options, &self.inline_images);
        }
    }

    /// Fetches the open conversation's `cid:` images, then renders it again with them, as the
    /// Electron reading pane does. An image that fails to load stays out.
    fn load_inline_images(&mut self, generation: u64, cx: &mut Context<Self>) {
        let Some(thread) = &self.open_thread else {
            return;
        };
        let mut requests = Vec::new();
        for message in thread["messages"].as_array().into_iter().flatten() {
            let (Some(message_id), Some(account_id)) =
                (message["id"].as_str(), message["accountId"].as_str())
            else {
                continue;
            };
            for attachment in message["attachments"].as_array().into_iter().flatten() {
                let (Some(content_id), Some(attachment_id), Some(mime_type)) = (
                    attachment["contentId"].as_str(),
                    attachment["id"].as_str(),
                    attachment["mimeType"].as_str(),
                ) else {
                    continue;
                };
                let request = self.bridge.request::<String>(
                    "fluxmail:attachment:inline",
                    json!({
                        "accountId": account_id,
                        "messageId": message_id,
                        "attachmentId": attachment_id,
                        "mimeType": mime_type,
                    }),
                );
                let (message_id, content_id) = (message_id.to_string(), content_id.to_string());
                requests.push(async move { (message_id, content_id, request.await) });
            }
        }
        if requests.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let results = futures::future::join_all(requests).await;
            this.update(cx, |this, cx| {
                if generation != this.thread_generation {
                    return;
                }
                for (message_id, content_id, result) in results {
                    match result {
                        Ok(data) => {
                            this.inline_images
                                .entry(message_id)
                                .or_default()
                                .insert(content_id, data);
                        }
                        Err(error) => log::warn!("an inline image didn't load: {error}"),
                    }
                }
                this.show_open_thread();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The request that writes an attachment of the open conversation, and its file name. Only
    /// the file's own name is kept, never a folder the message names.
    fn attachment_request(&self, message_id: &str, attachment_id: &str) -> Option<(Value, String)> {
        let message = self.open_thread.as_ref()?["messages"]
            .as_array()?
            .iter()
            .find(|message| message["id"] == message_id)?;
        let attachment = message["attachments"]
            .as_array()?
            .iter()
            .find(|attachment| attachment["id"] == attachment_id)?;
        let filename = Path::new(attachment["filename"].as_str().unwrap_or_default())
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment".to_string());
        let request = json!({
            "accountId": message["accountId"].as_str()?,
            "messageId": message_id,
            "attachmentId": attachment_id,
        });
        Some((request, filename))
    }

    /// Saves an attachment of the open conversation where the user picks, as the Electron app's
    /// attachment buttons do.
    fn save_attachment(&mut self, message_id: &str, attachment_id: &str, cx: &mut Context<Self>) {
        let Some((request, filename)) = self.attachment_request(message_id, attachment_id) else {
            return;
        };
        let downloads = std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Downloads"))
            .unwrap_or_default();
        let destination = cx.prompt_for_new_path(&downloads, Some(&filename));
        cx.spawn(async move |this, cx| match destination.await {
            Ok(Ok(Some(path))) => {
                this.update(cx, |this, cx| this.write_attachment(request, &path, cx))
                    .ok();
            }
            Ok(Ok(None)) | Err(_) => {}
            Ok(Err(error)) => {
                this.update(cx, |this, cx| this.show_toast(error.to_string(), None, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn write_attachment(&mut self, mut request: Value, path: &Path, cx: &mut Context<Self>) {
        request["path"] = json!(path);
        let write = self
            .bridge
            .request::<Value>("fluxmail:native:attachment:write", request);
        cx.spawn(async move |this, cx| {
            if let Err(error) = write.await {
                this.update(cx, |this, cx| this.show_toast(error.to_string(), None, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// The nth file attached to the open conversation, for demo steps: (message ID, attachment ID).
    fn demo_attachment(&self, index: usize) -> Option<(String, String)> {
        self.open_thread.as_ref()?["messages"]
            .as_array()?
            .iter()
            .flat_map(|message| {
                message["attachments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|attachment| attachment["disposition"] != "inline")
                    .map(move |attachment| (message, attachment))
            })
            .nth(index)
            .and_then(|(message, attachment)| {
                Some((
                    message["id"].as_str()?.to_string(),
                    attachment["id"].as_str()?.to_string(),
                ))
            })
    }

    /// The Electron app's `Splash` with an error: data from a newer Fluxmail asks for an update
    /// and offers Try again, and any other failure offers Restart Fluxmail. An update that is
    /// ready to install replaces either with Restart to update.
    fn render_failure(
        &self,
        message: SharedString,
        incompatible: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let action = if self.update_status.is_ready() {
            account_setup::primary_button(
                "install-update",
                "Restart to update",
                false,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| this.install_update(cx)),
            )
            .into_any_element()
        } else {
            secondary_button("restart", theme)
                .text_size(px(13.))
                .child(if incompatible {
                    "Try again"
                } else {
                    "Restart Fluxmail"
                })
                .on_click(|_, _, cx| crate::termination::restart(cx))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(gpui::img("brand/icon.png").size(px(58.)).mb(px(14.)))
            .child(
                div()
                    .mb(px(10.))
                    .text_size(px(26.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.ink)
                    .child(if incompatible {
                        "Update Fluxmail to continue"
                    } else {
                        "An error occurred"
                    }),
            )
            .child(
                div()
                    .max_w(px(440.))
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .text_center()
                    .text_color(theme.muted)
                    .child(message),
            )
            .child(div().mt(px(18.)).child(action))
    }

    fn close_thread(&mut self, cx: &mut Context<Self>) {
        if self.wait_to_leave(|this, cx| this.close_thread(cx), cx) {
            return;
        }
        self.reply_context = None;
        self.finished_draft = None;
        self.forget_undone_draft();
        self.drop_find(cx);
        self.drop_preview(cx);
        self.selected = None;
        self.open_summary = None;
        self.open_thread = None;
        self.thread_generation += 1;
        cx.notify();
    }

    fn select_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(mut summary) = self.threads.get(index).cloned() else {
            return;
        };
        let switching = self.selected.as_ref() != Some(&summary.key());
        if switching {
            let key = summary.key();
            if self.wait_to_leave(move |this, cx| this.open_row_by_key(&key, cx), cx) {
                return;
            }
        }
        if switching {
            self.reply_context = None;
            self.drop_find(cx);
            self.drop_preview(cx);
            if self
                .pending_reply
                .as_ref()
                .is_some_and(|(target, _)| !target.names(&summary))
            {
                self.pending_reply = None;
            }
        }
        // Opening a scheduled message cancels its schedule, so it opens as a draft to edit, as
        // in the Electron app. A message waiting out its undo delay opens as it is, and loading
        // the open conversation again never cancels anything.
        let cancel = summary
            .schedule_id
            .take_if(|_| switching && !summary.pending_send)
            .map(|schedule_id| {
                self.bridge.request::<Value>(
                    "fluxmail:draft:cancel-scheduled",
                    json!({ "scheduleId": schedule_id }),
                )
            });
        // The row is no longer scheduled, so it keeps its key, and its highlight, when the list
        // reloads without the schedule.
        if cancel.is_some() {
            log::debug!("opening row {index} cancels its schedule");
            self.threads[index].schedule_id = None;
        }
        let target = ThreadTarget::of(&summary);
        let unread = summary.unread;
        let key = summary.key();
        log::debug!("opening row {index}");
        if switching {
            self.finished_draft = None;
            self.forget_undone_draft();
        }
        self.selected = Some(key.clone());
        self.open_summary = Some(summary.clone());
        if switching {
            self.schedule_prefetch(cx);
        }
        self.list_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        self.thread_generation += 1;
        let generation = self.thread_generation;
        let bridge = self.bridge.clone();
        let params = json!(target);
        let request = async move {
            if let Some(cancel) = cancel {
                cancel.await?;
            }
            bridge
                .request::<Value>("fluxmail:mail:thread", params)
                .await
        };
        // A conversation from the cache opens at once. One that takes longer replaces the previous
        // conversation with "Loading…", so the pane never shows one conversation under another's
        // highlight for long.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOADING_DELAY).await;
            this.update(cx, |this, cx| {
                if generation == this.thread_generation
                    && !this
                        .open_summary
                        .as_ref()
                        .is_some_and(|summary| this.shows(summary))
                {
                    this.open_thread = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                if generation != this.thread_generation {
                    return;
                }
                match result {
                    Ok(thread) => {
                        this.open_thread = Some(thread);
                        this.inline_images.clear();
                        this.show_open_thread();
                        this.load_inline_images(generation, cx);
                        this.load_draft(summary, generation, cx);
                        this.load_reply_options(generation, cx);
                        if unread {
                            // Marked here too, so mark unread right away sends markUnread.
                            if let Some(row) = this.threads.iter_mut().find(|row| row.key() == key)
                            {
                                row.unread = false;
                            }
                            this.mark_opened_read(target, cx);
                        }
                    }
                    Err(error) => {
                        this.close_thread(cx);
                        this.show_toast(error.to_string(), None, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let next = self.selected_index().map_or(0, |index| index + 1);
        if next + 10 >= self.threads.len() {
            self.load_more(cx);
        }
        self.select_index(next.min(self.threads.len().saturating_sub(1)), cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let previous = self
            .selected_index()
            .map_or(0, |index| index.saturating_sub(1));
        self.select_index(previous, cx);
    }

    /// The account of the conversation the pane shows or is loading.
    fn open_account_id(&self) -> Option<String> {
        let summary = self.open_summary.as_ref()?;
        (self.selected.as_ref() == Some(&summary.key())).then(|| summary.account_id.clone())
    }

    /// Whether the pane has finished loading `summary`'s conversation. A thread ID can be in
    /// more than one account, so the account has to match too.
    fn shows(&self, summary: &ThreadSummary) -> bool {
        self.open_thread.as_ref().is_some_and(|thread| {
            thread["id"] == summary.id.as_str()
                && thread["accountId"] == summary.account_id.as_str()
        })
    }

    /// `e`: archives (or restores, in Trash) the checked conversations or the open one.
    fn archive(&mut self, _: &Archive, _: &mut Window, cx: &mut Context<Self>) {
        let view = self.view();
        if actions::can_move(view) {
            let rows = self.key_targets();
            self.act_on(rows, actions::move_action(view), cx);
        }
    }

    /// `#`: trashes, or discards drafts and scheduled messages, as the Electron app does in each
    /// mailbox.
    fn trash(&mut self, _: &Trash, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.key_targets();
        if let Some(action) = self.delete_action_for(&rows) {
            self.act_on(rows, action, cx);
        }
    }

    /// `s`: stars or unstars the open conversation, never the checked ones.
    fn toggle_star(&mut self, _: &ToggleStar, _: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.open_target() else {
            return;
        };
        let action = if thread.starred { "unstar" } else { "star" };
        self.act_on(vec![thread], json!({ "type": action }), cx);
    }

    /// `u`: marks the conversations read if any of them is unread, and unread otherwise.
    fn toggle_read(&mut self, _: &ToggleRead, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.key_targets();
        let action = if rows.iter().any(|thread| thread.unread) {
            "markRead"
        } else {
            "markUnread"
        };
        self.act_on(rows, json!({ "type": action }), cx);
    }

    fn refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<Self>) {
        let request = self
            .bridge
            .request::<Value>("fluxmail:sync:refresh", self.list_params(None));
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                this.update(cx, |this, cx| this.show_toast(error.to_string(), None, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        let Some(undo) = self.toast.as_mut().and_then(|toast| toast.undo.take()) else {
            return;
        };
        self.toast = None;
        match undo {
            ToastUndo::Ready(token) => self.send_undo(token, None, cx),
            ToastUndo::Pending(action) => {
                log::debug!("undo waits for change {action}");
                self.undo_requested.insert(action);
            }
        }
        cx.notify();
    }

    /// Asks the mail service to undo a change, and reloads the list once it has. If the change
    /// can't be undone, a notice says so and `failed` runs.
    fn send_undo(&mut self, token: String, failed: Option<AfterChange>, cx: &mut Context<Self>) {
        log::debug!("undo");
        let request = self
            .bridge
            .request::<Value>("fluxmail:mail:undo", json!({ "token": token }));
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                // The service keeps only the latest change's undo, so an earlier one comes back
                // not undone.
                let undone = match result {
                    Ok(result) if result["undone"].as_bool() != Some(false) => true,
                    Ok(_) => {
                        this.show_notice(UNDO_FAILED.into(), cx);
                        false
                    }
                    Err(error) => {
                        this.show_notice(error.to_string(), cx);
                        false
                    }
                };
                if let Some(failed) = failed.filter(|_| !undone) {
                    failed(this, cx);
                }
                this.refresh_threads(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Shows a toast. A message without an Undo of its own, such as an error, goes in a notice
    /// above a toast that has one instead of taking its Undo away.
    fn show_toast(&mut self, text: String, undo: Option<ToastUndo>, cx: &mut Context<Self>) {
        if undo.is_none()
            && self
                .toast
                .as_ref()
                .is_some_and(|toast| toast.undo.is_some())
        {
            return self.show_notice(text, cx);
        }
        self.show_toast_covering(text, undo, HashSet::new(), cx);
    }

    /// Shows a toast whose Undo undoes the change to the conversations it `covers`.
    fn show_toast_covering(
        &mut self,
        text: String,
        undo: Option<ToastUndo>,
        covers: HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        log::debug!(
            "toast {text:?}, undo {}",
            match undo {
                Some(ToastUndo::Pending(_)) => "pending",
                Some(ToastUndo::Ready(_)) => "ready",
                None => "none",
            }
        );
        let pending = matches!(undo, Some(ToastUndo::Pending(_)));
        self.toast_sequence += 1;
        self.toast = Some(Toast {
            version: self.toast_sequence,
            text: text.into(),
            undo,
            covers,
            _dismiss: Task::ready(()),
        });
        // A change's toast stays until the mail service answers, unless it never does.
        self.dismiss_toast_later(
            if pending {
                PENDING_TOAST_LIMIT
            } else {
                TOAST_DURATION
            },
            cx,
        );
        cx.notify();
    }

    /// Hides the toast after `duration`, unless another replaces it first.
    fn dismiss_toast_later(&mut self, duration: Duration, cx: &mut Context<Self>) {
        let dismiss = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            })
            .ok();
        });
        if let Some(toast) = self.toast.as_mut() {
            toast._dismiss = dismiss;
        }
    }

    fn count_for(&self, mailbox: Mailbox) -> Option<u32> {
        let counts = self.sidebar_counts();
        let count = match mailbox {
            Mailbox::Inbox => counts.unread_count,
            Mailbox::Drafts => counts.draft_count,
            Mailbox::Scheduled => counts.scheduled_count,
            _ => 0,
        };
        (count > 0).then_some(count)
    }

    /// Compose, in the sidebar's titlebar or, while the sidebar is hidden, the list's.
    fn compose_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        div()
            .id("compose")
            .size(px(31.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .text_color(theme.muted)
            .hover(|button| button.bg(theme.field_strong).text_color(theme.ink))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.open_compose(&Compose, window, cx)
            }))
            .tooltip(tooltip::Tooltip::build("Compose", Some("C")))
            .child(svg().path("icons/pencil.svg").size(px(16.)).text_color(
                if self.composer.is_some() {
                    theme.ink
                } else {
                    theme.muted
                },
            ))
    }

    fn render_sidebar(
        &self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        div()
            .flex_none()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.hairline)
            .child(
                div()
                    .id("sidebar-titlebar")
                    .h(px(TITLEBAR_HEIGHT))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(2.))
                    .px(px(8.))
                    .child(self.sidebar_toggle(cx))
                    .child(self.compose_button(cx)),
            )
            .children(self.render_account_picker(width, cx))
            .child(
                scrollbar::with_scrollbar(
                    "sidebar-scrollbar",
                    div()
                        .id("sidebar-nav")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.sidebar_scroll)
                        .px(px(8.))
                        .pb(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(Mailbox::ALL.into_iter().map(|mailbox| {
                            let selected = self.query.is_none()
                                && self.label.is_none()
                                && mailbox == self.mailbox;
                            nav_item(
                                mailbox.view().into(),
                                mailbox.icon(),
                                mailbox.title().into(),
                                selected,
                                self.count_for(mailbox),
                                theme,
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.open_mailbox(mailbox, cx)
                                }),
                            )
                            .into_any_element()
                        }))
                        .children(self.render_sidebar_labels(cx)),
                    &self.sidebar_scroll,
                    theme.muted,
                    window,
                    cx,
                )
                .flex_1()
                .min_h_0(),
            )
            .child(
                div()
                    .pl(px(18.))
                    .pr(px(10.))
                    .pb(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(self.render_sidebar_update(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.))
                            .text_color(theme.muted)
                            .child(match (&self.sync_error, self.syncing) {
                                (Some(error), _) => error.clone(),
                                (None, true) => "Syncing…".into(),
                                (None, false) => SharedString::default(),
                            }),
                    )
                    .child(icon_button(
                        "settings",
                        "icons/settings.svg",
                        theme.ink_soft,
                        theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_settings(&OpenSettings, window, cx)
                        }),
                    )),
            )
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let thread = &self.threads[index];
        let key = thread.key();
        let selected = self.selected.as_deref() == Some(key.as_str());
        let context_open = self.menu_row() == Some(key.as_str());
        let hovered = self.hovered_row.as_deref() == Some(key.as_str());
        let label = thread.draft_label();
        let weight = if thread.unread {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        };
        div()
            // Named for its conversation, not its place, so a row that moves up under the pointer
            // when the one above leaves starts unhovered and hears the pointer enter it. With the
            // place as its ID, it would take over the hover and the half-made click of the row
            // that left, and show no buttons until the pointer left and came back.
            .id(SharedString::from(format!("thread:{key}")))
            .relative()
            .h(px(ROW_HEIGHT))
            .w_full()
            .px(px(14.))
            .pt(px(13.))
            .flex()
            .gap(px(8.))
            .border_b_1()
            .border_color(theme.hairline_soft)
            .bg(if selected {
                theme.row_selected
            } else if context_open {
                theme.row_hover
            } else {
                theme.panel
            })
            .when(!selected, |row| row.hover(|row| row.bg(theme.row_hover)))
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.hovered_row = Some(key.clone());
                    } else if this.hovered_row.as_ref() == Some(&key) {
                        this.hovered_row = None;
                    }
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.select_index(index, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_row_menu(index, event.position, window, cx);
                }),
            )
            .child(selection::checkbox(
                ("check", index),
                if self.checked.contains(&key) {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                },
                20.,
                theme,
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.toggle_checked(index, cx);
                }),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(13.))
                            .when(thread.unread, |line| {
                                // The Electron app's unread dot is this blue in both appearances.
                                line.child(
                                    div()
                                        .size(px(8.))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(gpui::rgb(0x3b82f6)),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .gap(px(4.))
                                    .font_weight(weight)
                                    .text_color(theme.ink)
                                    // Long names are cut short, so the label always shows.
                                    .children(thread.names().map(|names| {
                                        div().min_w_0().truncate().child(match label {
                                            Some(_) => format!("{names},"),
                                            None => names.to_string(),
                                        })
                                    }))
                                    .children(label.map(|label| {
                                        div().flex_none().text_color(theme.danger).child(label)
                                    })),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .text_color(theme.muted)
                                    .child(format_date(&thread.date)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            // Room for the star, which sits at the end of this line.
                            .when(thread.starred, |line| line.pr(px(row_actions::STAR_ROOM)))
                            .text_size(px(13.))
                            .text_color(theme.ink)
                            .font_weight(weight)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(if thread.subject.is_empty() {
                                        "(no subject)".to_string()
                                    } else {
                                        thread.subject.clone()
                                    }),
                            )
                            .when(thread.message_count > 1, |line| {
                                line.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(theme.muted)
                                        .child(thread.message_count.to_string()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .items_center()
                            .text_size(px(12.))
                            .text_color(theme.muted)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(thread.snippet.clone()),
                            )
                            .when(thread.has_attachments, |line| {
                                line.child(
                                    svg()
                                        .path("icons/paperclip.svg")
                                        .size(px(12.))
                                        .flex_none()
                                        .text_color(theme.muted),
                                )
                            }),
                    ),
            )
            .when(hovered, |row| row.child(self.render_row_actions(index, cx)))
            .when(thread.starred && !hovered, |row| {
                row.child(row_actions::resting_star(theme))
            })
            .into_any_element()
    }

    fn render_list(
        &self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let count = self.threads.len();
        let sidebar_hidden = self.panes.sidebar_collapsed;
        div()
            .flex_none()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.panel)
            .border_r_1()
            .border_color(theme.hairline)
            .child(
                div()
                    .id("list-titlebar")
                    .h(px(TITLEBAR_HEIGHT))
                    .flex_none()
                    .px(px(12.))
                    .pt(px(8.))
                    .flex()
                    .items_start()
                    .gap(px(4.))
                    // With the sidebar hidden, its buttons move here, right of the traffic lights.
                    .when(sidebar_hidden, |bar| {
                        bar.pl(px(panes::TRAFFIC_LIGHTS_INSET))
                            .child(self.sidebar_buttons(cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .relative()
                            .child(self.search.clone())
                            .children(self.render_search_suggestions(window, cx)),
                    ),
            )
            .child(self.render_title_row(cx))
            .child(if count == 0 {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(theme.muted)
                    .child(
                        if matches!(self.status, Status::Starting) || self.loading_list {
                            if self.query.is_some() {
                                "Searching…"
                            } else {
                                "Loading…"
                            }
                        } else if self.syncing && self.query.is_none() {
                            "Loading…"
                        } else if self.query.is_some() {
                            "No matches"
                        } else {
                            "No conversations"
                        },
                    )
                    .into_any_element()
            } else {
                let handle = self.list_scroll.0.borrow().base_handle.clone();
                scrollbar::with_scrollbar(
                    "threads-scrollbar",
                    uniform_list(
                        "threads",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            if range.end + 10 >= this.threads.len() {
                                this.load_more(cx);
                            }
                            range
                                .filter(|index| *index < this.threads.len())
                                .map(|index| this.render_row(index, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.list_scroll)
                    .size_full(),
                    &handle,
                    theme.muted,
                    window,
                    cx,
                )
                .flex_1()
                .min_h_0()
                .into_any_element()
            })
    }

    /// Whether the reading pane shows the reader: not while a draft fills it.
    fn reader_shown(&self) -> bool {
        self.draft
            .as_ref()
            .is_none_or(|draft| draft.beside_messages)
    }

    /// The subject and label chips for the reader to show above the open conversation.
    fn reader_header(&self) -> Option<crate::reader::ReaderHeader> {
        let thread = self.open_thread.as_ref()?;
        Some(crate::reader::ReaderHeader {
            subject: subject(thread),
            labels: self.chip_labels(),
        })
    }

    /// Sends the reader the open conversation's header, which it skips if it shows it already.
    fn sync_reader_header(&mut self) {
        let header = self.reader_header();
        if let Some(reader) = &mut self.reader {
            reader.set_header(header);
        }
    }

    fn render_reading_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let view = self.view();
        let has_labels = !self.available_labels().is_empty();
        let open = self.open_thread.as_ref();
        let starred = self
            .selected_index()
            .is_some_and(|index| self.threads[index].starred);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.paper)
            .child(
                div()
                    .id("reader-titlebar")
                    .h(px(TITLEBAR_HEIGHT))
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    // An empty pane has no toolbar to set apart.
                    .when(open.is_some() || self.draft.is_some(), |bar| {
                        bar.border_b_1().border_color(theme.hairline_soft)
                    })
                    // The Electron app's reading pane toolbar, which always acts on the open
                    // conversation, even while others are checked.
                    .when(open.is_some(), |toolbar| {
                        toolbar
                            .when(actions::can_move(view), |toolbar| {
                                toolbar.child(icon_button(
                                    actions::move_label(view),
                                    if view == "trash" {
                                        "icons/undo-2.svg"
                                    } else {
                                        "icons/archive.svg"
                                    },
                                    theme.ink_soft,
                                    theme,
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.act_on_open(actions::move_action(view), cx)
                                    }),
                                ))
                            })
                            .when_some(
                                self.delete_action_for(&self.open_target()),
                                |toolbar, action| {
                                    toolbar.child(icon_button(
                                        actions::delete_label(view),
                                        "icons/trash.svg",
                                        theme.ink_soft,
                                        theme,
                                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.act_on_open(action.clone(), cx)
                                        }),
                                    ))
                                },
                            )
                            .child(icon_button(
                                "Mark unread",
                                "icons/mail-open.svg",
                                theme.ink_soft,
                                theme,
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.act_on_open(json!({ "type": "markUnread" }), cx)
                                }),
                            ))
                            .when(has_labels, |toolbar| {
                                toolbar.child(icon_button(
                                    "Apply label",
                                    "icons/tag.svg",
                                    theme.ink_soft,
                                    theme,
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let items = this.label_menu(true);
                                        this.open_menu(items, false, window, cx);
                                    }),
                                ))
                            })
                            .when(view != "scheduled", |toolbar| {
                                toolbar.child(icon_button(
                                    "More actions",
                                    "icons/ellipsis.svg",
                                    theme.ink_soft,
                                    theme,
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let spam = menu::MenuItem::new(
                                            "Mark as spam",
                                            Some("icons/shield-exclamation-point.svg"),
                                            |this, _, cx| {
                                                this.act_on_open(
                                                    json!({ "type": "move", "folder": "spam" }),
                                                    cx,
                                                )
                                            },
                                        );
                                        this.open_menu(vec![spam], false, window, cx);
                                    }),
                                ))
                            })
                            .child(div().flex_1())
                            .child(icon_button(
                                "star",
                                "icons/star.svg",
                                if starred { theme.gold } else { theme.ink_soft },
                                theme,
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.toggle_star(&ToggleStar, window, cx)
                                }),
                            ))
                    }),
            )
            .child(match open {
                Some(thread) => {
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .children(self.render_find_bar(cx))
                        // The reader shows the subject above the messages, where it scrolls with
                        // them. A draft that fills the pane has no reader, so it goes here.
                        .when(!self.reader_shown(), |pane| {
                            pane.child(
                                div()
                                    .px(px(12.))
                                    .pt(px(14.))
                                    .pb(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(22.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme.ink)
                                            .child(subject(thread)),
                                    )
                                    .children(self.render_label_chips(cx)),
                            )
                        })
                        // A draft goes under the conversation, or fills the pane when it is all the
                        // conversation has.
                        .when(self.reader_shown(), |pane| {
                            // The web view sizes itself to its parent, so the parent needs a
                            // definite size rather than one that flex layout works out.
                            // Inset from the left, where the list's handle takes presses.
                            pane.child(
                                div().flex_1().min_h(px(140.)).relative().child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .right_0()
                                        .left(px(panes::READER_INSET))
                                        .children(
                                            self.reader.as_ref().map(|reader| reader.view.clone()),
                                        ),
                                ),
                            )
                        })
                        .children(self.draft.as_ref().map(|draft| {
                            div()
                                .when(draft.beside_messages, |slot| slot.flex_none().h(px(380.)))
                                .when(!draft.beside_messages, |slot| slot.flex_1().min_h_0())
                                .px(px(12.))
                                .pt(px(8.))
                                .pb(px(12.))
                                .child(draft.composer.clone())
                        }))
                        .when(self.draft.is_none(), |pane| {
                            match (&self.reply, &self.closing_reply) {
                                (Some(reply), _) => {
                                    pane.child(self.render_reply_slot(&reply.composer, reply.rises))
                                }
                                (None, Some((closing, thread)))
                                    if thread.as_deref()
                                        == self
                                            .open_summary
                                            .as_ref()
                                            .map(|summary| summary.id.as_str()) =>
                                {
                                    let actions = self
                                        .render_reply_actions(cx)
                                        .map(IntoElement::into_any_element);
                                    pane.child(self.render_closing_reply(closing, actions))
                                }
                                (None, _) => pane.children(self.render_reply_actions(cx)),
                            }
                        })
                        .into_any_element()
                }
                None => div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(theme.muted)
                    .child(if self.selected.is_some() {
                        "Loading…"
                    } else {
                        "No conversation selected"
                    })
                    .into_any_element(),
            })
    }

    /// Reply, Reply all and Forward under the conversation, as in the Electron reading pane.
    fn render_reply_actions(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let context = self.reply_context.as_ref()?;
        let theme = self.theme;
        let button = |id: &'static str, icon: &'static str, label: &'static str| {
            secondary_button(id, theme)
                .child(svg().path(icon).size(px(16.)).text_color(theme.ink_soft))
                .child(label)
        };
        Some(
            div()
                .flex_none()
                .flex()
                .gap(px(8.))
                .px(px(12.))
                .py(px(12.))
                .child(
                    button("reply", "icons/reply.svg", "Reply").on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.open_reply(compose::ReplyKind::Reply, window, cx)
                        },
                    )),
                )
                .when(context.offers_reply_all(), |actions| {
                    actions.child(
                        button("reply-all", "icons/reply-all.svg", "Reply all").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_reply(compose::ReplyKind::ReplyAll, window, cx)
                            }),
                        ),
                    )
                })
                .child(
                    button("forward", "icons/forward.svg", "Forward").on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.open_reply(compose::ReplyKind::Forward, window, cx)
                        },
                    )),
                ),
        )
    }

    /// The sent messages' notices above the latest toast, in the window's bottom right corner, as
    /// in the Electron app.
    fn render_toasts(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut entries = self.delivery_toasts(cx);
        entries.extend(self.toast.as_ref().map(|toast| toasts::ToastEntry {
            key: "toast".into(),
            version: toast.version.to_string().into(),
            text: toast.text.clone(),
            action: toast.undo.is_some().then(|| {
                let undo: toasts::Handler = Rc::new(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.undo(&Undo, window, cx)),
                );
                ("Undo", undo)
            }),
            on_dismiss: Rc::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toast = None;
                cx.notify();
            })),
        }));
        self.render_toast_stack(entries, cx)
    }
}

/// A sidebar row for a mailbox or label.
fn nav_item(
    id: SharedString,
    icon: &'static str,
    title: SharedString,
    selected: bool,
    count: Option<u32>,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(37.))
        .flex_none()
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .text_size(px(13.))
        .text_color(theme.ink)
        .when(selected, |row| {
            row.bg(theme.row_selected).font_weight(FontWeight::SEMIBOLD)
        })
        .when(!selected, |row| row.hover(|row| row.bg(theme.nav_hover)))
        .on_click(on_click)
        .child(
            svg()
                .path(icon)
                .size(px(16.))
                .flex_none()
                .text_color(theme.ink_soft),
        )
        .child(div().flex_1().min_w_0().truncate().child(title))
        .children(count.map(|count| {
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.ink_soft)
                .child(count.to_string())
        }))
}

/// A bordered text button, the Electron app's `.text-button` and reply buttons.
fn secondary_button(id: &'static str, theme: Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(35.))
        .px(px(13.))
        .flex()
        .items_center()
        .gap(px(7.))
        .rounded(px(9.))
        .border_1()
        .border_color(theme.hairline)
        .bg(theme.paper)
        .text_size(px(11.))
        .font_weight(FontWeight(560.))
        .text_color(theme.ink_soft)
        .hover(|button| button.bg(theme.accent_faint).text_color(theme.accent_deep))
}

fn icon_button(
    id: &'static str,
    icon: &'static str,
    color: gpui::Rgba,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    icon_button_with(
        id,
        svg().path(icon).size(px(17.)).text_color(color),
        theme,
        on_click,
    )
}

/// The strip across the top of the window, or of an overlay that covers it, that moves the window
/// as a titlebar would. The window handles titlebar drags itself (`app_owns_titlebar_drag`),
/// because AppKit would otherwise move it from any press near its top edge, such as one that
/// selects text in the search field. Painted under the titlebar's controls, it skips a press that
/// a control claims with `prevent_default`, as focusable elements such as the search field and
/// the icon buttons do. A press it takes doesn't reach what lies under it, so it neither moves
/// focus nor closes an overlay.
fn titlebar_drag(id: &'static str, window: &mut Window, cx: &mut App) -> gpui::Stateful<gpui::Div> {
    // Whether the left button went down here, so moving the pointer moves the window.
    let pressed = window.use_keyed_state(id, cx, |_, _| false);
    // The pointer can leave the strip before its first move, as in a quick drag down, so the move
    // that starts the drag and the release that ends a press are heard anywhere in the window.
    let listeners = canvas(|_, _, _| {}, {
        let pressed = pressed.clone();
        move |_, _, window, _| {
            window.on_mouse_event({
                let pressed = pressed.clone();
                move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && pressed.update(cx, |pressed, _| std::mem::take(pressed))
                        && event.pressed_button == Some(MouseButton::Left)
                    {
                        window.start_window_move();
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    pressed.update(cx, |pressed, _| *pressed = false);
                }
            });
        }
    })
    .size_full();
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(TITLEBAR_HEIGHT))
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                let claimed = window.default_prevented();
                let double = event.click_count == 2;
                pressed.update(cx, |pressed, _| *pressed = !claimed && !double);
                if claimed {
                    return;
                }
                cx.stop_propagation();
                if double {
                    window.titlebar_double_click();
                }
            },
        )
        .child(listeners)
}

/// An icon button showing `icon`, such as one that animates.
fn icon_button_with(
    id: &'static str,
    icon: impl IntoElement,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        // `field` is too close to the sidebar's background to show there.
        .hover(|button| button.bg(theme.field_strong))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(on_click)
        .child(icon)
}

/// Formats a thread date the way the list does: a time for today, a day for this year, and a
/// full date before that.
fn format_date(value: &str) -> String {
    let Ok(date) = DateTime::parse_from_rfc3339(value) else {
        return String::new();
    };
    let date = date.with_timezone(&Local);
    let now = Local::now();
    if date.date_naive() == now.date_naive() {
        date.format("%-I:%M %p").to_string()
    } else if date.format("%Y").to_string() == now.format("%Y").to_string() {
        date.format("%b %-d").to_string()
    } else {
        date.format("%b %-d, %Y").to_string()
    }
}

impl Focusable for MailWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Asks the mail service to sign remote image URLs through the image relay, for the reader or a
/// composer's quoted message. The service signs at most MAX_RELAY_URLS per request, so larger
/// lists go in batches. Resolves to relay URLs by original URL.
fn sign_relay_urls(
    bridge: &Bridge,
    urls: &[String],
) -> impl std::future::Future<Output = anyhow::Result<Value>> + 'static {
    let requests = urls
        .chunks(MAX_RELAY_URLS)
        .map(|chunk| {
            bridge.request::<serde_json::Map<String, Value>>("fluxmail:images:proxy", json!(chunk))
        })
        .collect::<Vec<_>>();
    async move {
        let maps = futures::future::try_join_all(requests).await?;
        Ok(Value::Object(maps.into_iter().flatten().collect()))
    }
}

/// Draws a frame now, for a scripted demo. A hidden window, as in a headless run, can go a long
/// time between frames, and GPUI only hit-tests clicks against the last frame and reports focus
/// changes while drawing. The window stays marked for redrawing, so a visible one still shows the
/// frame. Called from the window, not inside an update of the view, since drawing renders it.
fn draw_now(cx: &mut gpui::AsyncWindowContext) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.refresh();
    })
    .ok();
}

impl Render for MailWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let onboarding = self.onboarding();
        let account_setup = self
            .account_setup
            .as_ref()
            .map(|setup| setup.dialog.clone());
        let root = div()
            // The composer and the onboarding screen are modal, so the window's shortcuts are off
            // while one shows, wherever focus is.
            .key_context(
                match (onboarding, self.menu_open(), self.composer.is_some()) {
                    (true, _, _) => "MailWindow Onboarding",
                    (false, true, _) => "MailWindow Menu",
                    (false, false, true) => "MailWindow Composer",
                    (false, false, false) => "MailWindow",
                },
            )
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close_menu))
            .on_action(cx.listener(|this, _: &crate::Quit, _, cx| this.quit_after_saving(cx)))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::archive))
            .on_action(cx.listener(Self::trash))
            .on_action(cx.listener(Self::toggle_star))
            .on_action(cx.listener(Self::toggle_read))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::find_in_conversation))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::open_compose))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(|this, _: &Reply, window, cx| {
                this.open_reply(compose::ReplyKind::Reply, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ReplyAll, window, cx| {
                this.open_reply(compose::ReplyKind::ReplyAll, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Forward, window, cx| {
                this.open_reply(compose::ReplyKind::Forward, window, cx)
            }))
            .size_full()
            .relative()
            .flex()
            .bg(theme.sidebar)
            .text_color(theme.ink)
            .font_family(".SystemUIFont");
        // Painted first, so the titlebar's controls get the pointer before it does.
        let root = root.child(titlebar_drag("titlebar-drag", window, cx));
        match &self.status {
            Status::Failed {
                message,
                incompatible,
            } => root.child(self.render_failure(message.clone(), *incompatible, cx)),
            Status::Ready if onboarding => root
                .child(self.render_onboarding(cx))
                .children(account_setup)
                .children(self.render_toasts(cx)),
            _ => {
                let widths = self.panes.widths(f32::from(window.viewport_size().width));
                let sidebar = widths
                    .sidebar
                    .map(|width| self.render_sidebar(width, window, cx).into_any_element());
                let list = self.render_list(widths.list, window, cx).into_any_element();
                root.children(sidebar)
                    .child(list)
                    .child(self.render_reading_pane(cx))
                    .children(self.render_pane_handles(widths, cx))
                    .children(self.render_pane_drag(cx))
                    .children(self.render_preview(window, cx))
                    .children(self.render_settings(window, cx))
                    .children(account_setup)
                    .children(self.composer.as_ref().map(|(composer, _)| composer.clone()))
                    .children(self.closing_composer.clone())
                    .children(self.render_toasts(cx))
                    .children(self.render_menu(window, cx))
            }
        }
    }
}

/// A conversation's subject as the reading pane shows it.
fn subject(thread: &Value) -> String {
    thread
        .get("subject")
        .and_then(Value::as_str)
        .filter(|subject| !subject.is_empty())
        .unwrap_or("(no subject)")
        .to_string()
}
