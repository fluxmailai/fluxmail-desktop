//! Settings, drawn over the mail window as the Electron renderer's `SettingsDialog.tsx` is. Each
//! change saves through the mail service as soon as it is made. Accounts are added, reconnected
//! and removed through `accounts.rs`. Updates are not ported yet, so there is no update row.

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    MouseButton, ScrollHandle, SharedString, Subscription, Window, actions, div, prelude::*, px,
    rgba, svg,
};
use serde_json::{Value, json};

use super::{MailWindow, account_setup::Provider, updates::UpdateStatus};
use crate::{
    model::{Bootstrap, LicenseActivation, Telemetry},
    text_field::{TextField, TextFieldEvent},
    theme::Theme,
};

actions!(settings, [OpenSettings, CloseSettings]);

/// The key context of the dialog. The mail window's shortcuts are off while it is open.
pub const KEY_CONTEXT: &str = "Settings";

const UNDO_SEND_OPTIONS: [(u32, &str); 5] = [
    (0, "Off"),
    (5, "5 seconds"),
    (10, "10 seconds"),
    (20, "20 seconds"),
    (30, "30 seconds"),
];

const APPEARANCES: [(&str, &str, &str); 3] = [
    ("system", "System", "icons/monitor.svg"),
    ("light", "Light", "icons/sun.svg"),
    ("dark", "Dark", "icons/moon.svg"),
];

#[derive(Clone, Copy)]
enum Link {
    External(&'static str),
    LegalNotices,
}

const ABOUT_LINKS: [(&str, Link); 3] = [
    (
        "Source code",
        Link::External("https://github.com/fluxmailai/fluxmail-desktop"),
    ),
    ("Software licenses", Link::LegalNotices),
    ("Terms", Link::External("https://www.fluxmail.ai/terms")),
];

/// A setting that saves through its own channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Appearance,
    DockBadge,
    OpenNextAfterArchive,
    BlockRemoteImages,
    ImageRelay,
    UndoSend,
    Telemetry,
}

impl Control {
    /// The name a demo step uses.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "appearance" => Control::Appearance,
            "dock-badge" => Control::DockBadge,
            "open-next" => Control::OpenNextAfterArchive,
            "block-images" => Control::BlockRemoteImages,
            "image-relay" => Control::ImageRelay,
            "undo-send" => Control::UndoSend,
            "analytics" => Control::Telemetry,
            _ => return None,
        })
    }

    fn channel(self) -> &'static str {
        match self {
            Control::Appearance => "fluxmail:preferences:appearance:set",
            Control::DockBadge => "fluxmail:preferences:dock-badge:set",
            Control::OpenNextAfterArchive => "fluxmail:preferences:open-next-after-archive:set",
            Control::BlockRemoteImages => "fluxmail:preferences:block-remote-images:set",
            Control::ImageRelay => "fluxmail:preferences:image-relay:set",
            Control::UndoSend => "fluxmail:preferences:undo-send-delay:set",
            Control::Telemetry => "fluxmail:telemetry:set",
        }
    }

    fn read(self, bootstrap: &Bootstrap) -> Value {
        let preferences = &bootstrap.preferences;
        match self {
            Control::Appearance => json!(preferences.appearance),
            Control::DockBadge => json!(preferences.dock_badge),
            Control::OpenNextAfterArchive => json!(preferences.open_next_after_archive),
            Control::BlockRemoteImages => json!(preferences.block_remote_images),
            Control::ImageRelay => json!(preferences.image_relay),
            Control::UndoSend => json!(preferences.undo_send_delay_seconds),
            Control::Telemetry => json!(bootstrap.telemetry.enabled),
        }
    }

    /// Stores a value, or what the service saved. The analytics channel answers with the whole
    /// telemetry status rather than the value.
    fn write(self, bootstrap: &mut Bootstrap, value: &Value) {
        let preferences = &mut bootstrap.preferences;
        match self {
            Control::Appearance => {
                if let Some(appearance) = value.as_str() {
                    preferences.appearance = appearance.to_string();
                }
            }
            Control::UndoSend => {
                if let Some(seconds) = value.as_u64().and_then(|value| u32::try_from(value).ok()) {
                    preferences.undo_send_delay_seconds = seconds;
                }
            }
            Control::Telemetry => match value.as_bool() {
                Some(enabled) => bootstrap.telemetry.enabled = enabled,
                None => {
                    if let Ok(status) = serde_json::from_value::<Telemetry>(value.clone()) {
                        bootstrap.telemetry = status;
                    }
                }
            },
            Control::DockBadge
            | Control::OpenNextAfterArchive
            | Control::BlockRemoteImages
            | Control::ImageRelay => {
                let setting = match self {
                    Control::DockBadge => &mut preferences.dock_badge,
                    Control::OpenNextAfterArchive => &mut preferences.open_next_after_archive,
                    Control::BlockRemoteImages => &mut preferences.block_remote_images,
                    _ => &mut preferences.image_relay,
                };
                if let Some(enabled) = value.as_bool() {
                    *setting = enabled;
                }
            }
        }
    }

    /// As in Electron, the appearance changes once it is saved, and the rest change at once and
    /// go back if saving fails.
    fn optimistic(self) -> bool {
        self != Control::Appearance
    }

    /// The `settings` feature event Electron records for a change.
    fn feature_action(self, value: &Value) -> Option<&'static str> {
        match self {
            Control::UndoSend => None,
            Control::ImageRelay | Control::Telemetry => Some(if value == &Value::Bool(true) {
                "enabled"
            } else {
                "disabled"
            }),
            _ => Some("updated"),
        }
    }
}

struct Feedback {
    error: bool,
    message: SharedString,
}

pub struct Settings {
    open: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    license: Entity<TextField>,
    license_open: bool,
    license_busy: bool,
    license_feedback: Option<Feedback>,
    /// Controls with a change on its way, which ignore clicks until it is saved.
    busy: Vec<Control>,
    _license_events: Subscription,
}

impl Settings {
    pub fn new(theme: Theme, window: &mut Window, cx: &mut Context<MailWindow>) -> Self {
        let license = cx.new(|cx| {
            TextField::new(theme, cx)
                .placeholder("fluxmail_lic_...")
                .masked()
        });
        let license_events =
            cx.subscribe_in(&license, window, |this, _, event, window, cx| match event {
                TextFieldEvent::Submit(_) => this.activate_license(window, cx),
                TextFieldEvent::Cancel => this.close_license(window, cx),
                TextFieldEvent::Changed => {
                    if this.settings.license_feedback.take().is_some() {
                        cx.notify();
                    }
                }
                TextFieldEvent::Up
                | TextFieldEvent::Down
                | TextFieldEvent::Tab
                | TextFieldEvent::Click
                | TextFieldEvent::SubmitBack => {}
            });
        Self {
            open: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            license,
            license_open: false,
            license_busy: false,
            license_feedback: None,
            busy: Vec::new(),
            _license_events: license_events,
        }
    }

    pub fn set_theme(&self, theme: Theme, cx: &mut App) {
        self.license
            .update(cx, |field, cx| field.set_theme(theme, cx));
    }
}

impl MailWindow {
    pub(super) fn settings_open(&self) -> bool {
        self.settings.open
    }

    pub(super) fn focus_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.settings.focus, cx);
    }

    pub(super) fn open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bootstrap.is_none() || self.onboarding() {
            return;
        }
        // From the app menu, Settings takes the place of an attachment preview, as the composer
        // does.
        self.drop_preview(cx);
        self.settings.open = true;
        window.focus(&self.settings.focus, cx);
        cx.notify();
    }

    pub(super) fn close_settings(
        &mut self,
        _: &CloseSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_settings(cx);
        window.focus(&self.focus, cx);
    }

    pub(super) fn hide_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.open = false;
        self.settings.license_open = false;
        self.settings.license_feedback = None;
        self.settings
            .license
            .update(cx, |field, cx| field.clear(cx));
        // Reopened, Settings starts at the top, as Electron's dialog does.
        self.settings.scroll.set_offset(gpui::point(px(0.), px(0.)));
        cx.notify();
    }

    /// Saves a setting, showing it at once when the control is optimistic.
    pub(super) fn change_setting(
        &mut self,
        control: Control,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(previous) = self
            .bootstrap
            .as_ref()
            .map(|bootstrap| control.read(bootstrap))
        else {
            return;
        };
        if previous == value || self.settings.busy.contains(&control) {
            return;
        }
        self.settings.busy.push(control);
        if control.optimistic() {
            self.change_bootstrap(|bootstrap| control.write(bootstrap, &value), cx);
        }
        let request = self
            .bridge
            .request::<Value>(control.channel(), value.clone());
        let action = control.feature_action(&value);
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                this.settings.busy.retain(|busy| *busy != control);
                match result {
                    Ok(saved) => {
                        this.change_bootstrap(|bootstrap| control.write(bootstrap, &saved), cx);
                        if let Some(action) = action {
                            this.track_settings(action, cx);
                        }
                    }
                    Err(error) => {
                        if control.optimistic() {
                            this.change_bootstrap(
                                |bootstrap| control.write(bootstrap, &previous),
                                cx,
                            );
                        }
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

    /// Changes the bootstrap and shows the change: the theme, and the open conversation when its
    /// image settings changed.
    fn change_bootstrap(&mut self, change: impl FnOnce(&mut Bootstrap), cx: &mut Context<Self>) {
        let before = self.reader_options();
        let Some(bootstrap) = &mut self.bootstrap else {
            return;
        };
        change(bootstrap);
        self.update_theme(cx);
        self.update_dock_badge();
        if self.reader_options() != before {
            self.show_open_thread();
        }
        cx.notify();
    }

    fn track_settings(&self, action: &'static str, cx: &mut Context<Self>) {
        let request = self.bridge.request::<Value>(
            "fluxmail:analytics:feature",
            json!({ "feature": "settings", "action": action, "source": "settings" }),
        );
        cx.spawn(async move |_, _| {
            if let Err(error) = request.await {
                log::warn!("could not record a settings event: {error:#}");
            }
        })
        .detach();
    }

    fn open_link(&mut self, link: Link, cx: &mut Context<Self>) {
        let request = match link {
            Link::External(url) => self
                .bridge
                .request::<Value>("fluxmail:system:open-external", json!(url)),
            Link::LegalNotices => self
                .bridge
                .request::<Value>("fluxmail:system:open-legal-notices", Value::Null),
        };
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                this.update(cx, |this, cx| this.show_toast(error.to_string(), None, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn open_license(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.license_open = true;
        self.settings.license_feedback = None;
        let field = self.settings.license.focus_handle(cx);
        window.focus(&field, cx);
        cx.notify();
    }

    fn close_license(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.license_busy {
            return;
        }
        self.settings.license_open = false;
        self.settings.license_feedback = None;
        self.settings
            .license
            .update(cx, |field, cx| field.clear(cx));
        window.focus(&self.settings.focus, cx);
        cx.notify();
    }

    pub(super) fn activate_license(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.settings.license.read(cx).text().trim().to_string();
        if self.settings.license_busy || key.is_empty() {
            return;
        }
        self.settings.license_busy = true;
        self.settings.license_feedback = None;
        self.settings
            .license
            .update(cx, |field, cx| field.set_disabled(true, cx));
        let request = self
            .bridge
            .request::<LicenseActivation>("fluxmail:license:activate", json!(key));
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            this.update_in(cx, |this, window, cx| {
                this.settings.license_busy = false;
                this.settings
                    .license
                    .update(cx, |field, cx| field.set_disabled(false, cx));
                match result {
                    Ok(activation) => {
                        this.change_bootstrap(|bootstrap| bootstrap.license = activation.license, cx);
                        this.settings.license.update(cx, |field, cx| field.clear(cx));
                        this.settings.license_open = false;
                        // The field goes away with the form, so keyboard focus moves to the
                        // dialog, where Escape still closes it.
                        if this.settings.open {
                            window.focus(&this.settings.focus, cx);
                        }
                        this.settings.license_feedback = Some(Feedback {
                            error: false,
                            message: if activation.outcome == "activated" {
                                "License activated.".into()
                            } else {
                                "License key saved. Fluxmail will retry when it can reach the license server.".into()
                            },
                        });
                        this.track_settings("completed", cx);
                    }
                    Err(error) => {
                        this.settings.license_feedback = Some(Feedback {
                            error: true,
                            message: error.to_string().into(),
                        });
                        this.track_settings("failed", cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Scrolls the dialog's content, for demos.
    pub(super) fn demo_scroll_settings(&mut self, offset: f32, cx: &mut Context<Self>) {
        self.settings
            .scroll
            .set_offset(gpui::point(px(0.), px(-offset)));
        cx.notify();
    }

    /// Types a key into the license field and submits it, for demos.
    pub(super) fn demo_license(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_license(window, cx);
        self.settings
            .license
            .update(cx, |field, cx| field.set_text(key, window, cx));
        self.activate_license(window, cx);
    }

    pub(super) fn render_settings(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings.open {
            return None;
        }
        let bootstrap = self.bootstrap.as_ref()?;
        let theme = self.theme;
        let height = (window.viewport_size().height - px(80.)).min(px(730.));
        let backdrop = if theme.dark {
            rgba(0x0000008f)
        } else {
            rgba(0x191b1857)
        };
        let header = div()
            .h(px(58.))
            .flex_none()
            .pl(px(22.))
            .pr(px(14.))
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .text_size(px(23.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Settings"),
            )
            .child(super::icon_button(
                "close-settings",
                "icons/x.svg",
                theme.ink_soft,
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_settings(&CloseSettings, window, cx)
                }),
            ));
        let content = div()
            .id("settings-content")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.settings.scroll)
            .px(px(22.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(26.))
            .child(self.render_plan(bootstrap, cx))
            .child(self.render_accounts(bootstrap, cx))
            .child(self.render_appearance(bootstrap, cx))
            .child(section("Behavior", theme).child(self.toggle_row(
                Control::OpenNextAfterArchive,
                "Open next conversation after archiving",
                "When you archive an open conversation, open the next one in the list.",
                bootstrap.preferences.open_next_after_archive,
                true,
                cx,
            )))
            .child(self.render_sending(bootstrap, cx))
            .child(self.render_privacy(bootstrap, cx))
            .child(self.render_about(bootstrap, cx));
        let content = super::scrollbar::with_scrollbar(
            "settings-scrollbar",
            content,
            &self.settings.scroll,
            theme.muted,
            window,
            cx,
        )
        .flex_1()
        .min_h_0();
        Some(
            div()
                .id("settings-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(backdrop)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_settings(&CloseSettings, window, cx)
                    }),
                )
                .child(super::titlebar_drag("settings-titlebar-drag", window, cx))
                .child(
                    div()
                        .id("settings")
                        .key_context(KEY_CONTEXT)
                        .track_focus(&self.settings.focus)
                        .on_action(cx.listener(Self::close_settings))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(px(640.))
                        .h(height)
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .border_1()
                        .border_color(theme.hairline)
                        .rounded(px(18.))
                        .bg(theme.paper)
                        .shadow_lg()
                        .text_color(theme.ink)
                        .child(header)
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn render_plan(&self, bootstrap: &Bootstrap, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let license = &bootstrap.license;
        let settings = &self.settings;
        section("Plan", theme)
            // In a card like the account and update rows, so its text lines up with theirs.
            .child(
                row(theme)
                    .child(label(
                        format_plan(&license.plan),
                        format_plan_offer(license.max_members, license.max_accounts),
                        theme,
                    ))
                    .child(button(
                        "view-plans",
                        "View plans",
                        Some("icons/external-link.svg"),
                        false,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_link(Link::External("https://fluxmail.ai/pricing"), cx)
                        }),
                    )),
            )
            .child(if settings.license_open {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("License key"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().child(settings.license.clone()))
                            .child(button(
                                "activate-license",
                                if settings.license_busy {
                                    "Activating..."
                                } else {
                                    "Activate"
                                },
                                None,
                                settings.license_busy
                                    || settings.license.read(cx).text().trim().is_empty(),
                                theme,
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.activate_license(window, cx)
                                }),
                            ))
                            .child(text_button(
                                "cancel-license",
                                "Cancel",
                                None,
                                theme,
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.close_license(window, cx)
                                }),
                            )),
                    )
                    .child(help(
                        "Paste the key from your Fluxmail purchase. The desktop app, CLI, and MCP server use the same license.",
                        theme,
                    ))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .child(button(
                        "open-license",
                        "Activate license key",
                        None,
                        false,
                        theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| this.open_license(window, cx)),
                    ))
                    .into_any_element()
            })
            .children(settings.license_feedback.as_ref().map(|feedback| {
                div()
                    .text_size(px(12.))
                    .text_color(if feedback.error {
                        theme.danger
                    } else {
                        theme.accent
                    })
                    .child(feedback.message.clone())
            }))
            .children(license.warning.clone().map(|warning| {
                div()
                    .text_size(px(12.))
                    .text_color(theme.danger)
                    .child(warning)
            }))
    }

    fn render_accounts(&self, bootstrap: &Bootstrap, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let connecting = self.connecting;
        let rows = bootstrap
            .accounts
            .iter()
            .enumerate()
            .map(|(index, account)| {
                let reconnect = account.clone();
                let remove = account.clone();
                div()
                    .min_h(px(54.))
                    .pl(px(13.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(index > 0, |row| {
                        row.border_t_1().border_color(theme.hairline_soft)
                    })
                    .child(label(
                        account
                            .display_name
                            .clone()
                            .filter(|name| !name.is_empty())
                            .unwrap_or_else(|| account.email.clone()),
                        account.email.clone(),
                        theme,
                    ))
                    .child(
                        super::icon_button(
                            "reconnect-account",
                            "icons/refresh-cw.svg",
                            theme.ink_soft,
                            theme,
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if !this.connecting {
                                    this.reconnect_account(&reconnect, window, cx)
                                }
                            }),
                        )
                        .id(SharedString::from(format!("reconnect-{index}")))
                        .when(connecting, |button| button.opacity(0.5)),
                    )
                    .child(
                        super::icon_button(
                            "remove-account",
                            "icons/trash.svg",
                            theme.danger,
                            theme,
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.remove_account(&remove, window, cx)
                            }),
                        )
                        .id(SharedString::from(format!("remove-{index}"))),
                    )
            });
        section("Accounts", theme)
            .child(help(
                "Fluxmail uses the same connected accounts as the local Fluxmail MCP server.",
                theme,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .border_1()
                    .border_color(theme.hairline_soft)
                    .rounded(px(12.))
                    .bg(theme.panel)
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(button(
                        "add-gmail",
                        if connecting {
                            "Waiting for Google..."
                        } else {
                            "Add Gmail"
                        },
                        None,
                        connecting,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.connect_gmail(None, cx)),
                    ))
                    .child(button(
                        "add-outlook",
                        "Add Outlook",
                        None,
                        connecting,
                        theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_account_setup(Provider::Outlook, None, window, cx)
                        }),
                    ))
                    .child(button(
                        "add-imap",
                        "Add IMAP account",
                        None,
                        connecting,
                        theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_account_setup(Provider::Imap, None, window, cx)
                        }),
                    )),
            )
    }

    fn render_appearance(&self, bootstrap: &Bootstrap, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let busy = self.settings.busy.contains(&Control::Appearance);
        section("Appearance", theme)
            .child(help("Choose a theme, or follow your Mac setting.", theme))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .children(APPEARANCES.map(|(value, name, icon)| {
                        let selected = bootstrap.preferences.appearance == value;
                        choice(
                            SharedString::from(format!("appearance-{value}")),
                            name,
                            Some(icon),
                            selected,
                            busy,
                            theme,
                        )
                        .flex_1()
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.change_setting(Control::Appearance, json!(value), cx)
                            },
                        ))
                    })),
            )
            .child(self.toggle_row(
                Control::DockBadge,
                "Dock badge",
                "Show the unread count on the Fluxmail icon in the Dock.",
                bootstrap.preferences.dock_badge,
                true,
                cx,
            ))
    }

    fn render_sending(&self, bootstrap: &Bootstrap, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let busy = self.settings.busy.contains(&Control::UndoSend);
        section("Sending", theme).child(
            row(theme)
                .flex_col()
                .items_start()
                .gap(px(10.))
                .child(label(
                    "Undo send",
                    "Delay delivery so you have time to cancel a sent message.",
                    theme,
                ))
                .child(div().flex().gap(px(6.)).children(UNDO_SEND_OPTIONS.map(
                    |(seconds, name)| {
                        let selected = bootstrap.preferences.undo_send_delay_seconds == seconds;
                        choice(("undo-send", seconds), name, None, selected, busy, theme).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.change_setting(Control::UndoSend, json!(seconds), cx)
                            }),
                        )
                    },
                ))),
        )
    }

    fn render_privacy(&self, bootstrap: &Bootstrap, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let relay_available = bootstrap.license.can_use_private_image_relay;
        let telemetry = &bootstrap.telemetry;
        section("Privacy", theme)
            .child(self.toggle_row(
                Control::BlockRemoteImages,
                "Block remote images by default",
                "If you're not using the private image relay, we recommend keeping this on. Turning it off may expose your IP address to email senders.",
                bootstrap.preferences.block_remote_images,
                true,
                cx,
            ))
            .child(self.toggle_row(
                Control::ImageRelay,
                "Private image relay",
                if relay_available {
                    "Use Fluxmail's private hosted relay when you load remote images. This hides your IP address from the sender."
                } else if bootstrap.license.warning.is_some() {
                    "Renew your Fluxmail license to use the private image relay."
                } else {
                    "Private image relay is available on Pro, Team, and Enterprise."
                },
                bootstrap.preferences.image_relay,
                relay_available,
                cx,
            ))
            .child(self.toggle_row(
                Control::Telemetry,
                "Anonymous analytics",
                "Send anonymized analytics to help us improve our features, performance, and reliability. Your email content is never included.",
                telemetry.enabled,
                !telemetry.locked_by_environment,
                cx,
            ))
            .when(telemetry.locked_by_environment, |section| {
                section.child(help(
                    "Your environment has disabled analytics with DO_NOT_TRACK or FLUXMAIL_TELEMETRY.",
                    theme,
                ))
            })
    }

    fn render_about(&self, bootstrap: &Bootstrap, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        section("About", theme)
            .child(self.render_update_row(cx))
            // Each version is a card, as in the Electron app, so its text lines up with the
            // other cards' text.
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(row(theme).flex_1().child(label(
                        "Fluxmail Desktop version",
                        bootstrap.desktop_version.clone(),
                        theme,
                    )))
                    .child(row(theme).flex_1().child(label(
                        "Fluxmail engine version",
                        bootstrap.engine.version.clone(),
                        theme,
                    )))
                    .child(row(theme).flex_1().child(label(
                        "Shared data format",
                        bootstrap.engine.store_format.to_string(),
                        theme,
                    ))),
            )
            // The links' hover background reaches past their text, so the row moves left by
            // that inset to start the first link's text at the section's edge.
            .child(
                div()
                    .flex()
                    .ml(px(-8.))
                    .gap(px(6.))
                    .children(ABOUT_LINKS.map(|(name, link)| {
                        text_button(
                            name,
                            name,
                            Some("icons/external-link.svg"),
                            theme,
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_link(link, cx)
                            }),
                        )
                    })),
            )
    }

    /// Updates, with the Electron app's `UpdateRow` wording: what the updater is doing, and Check
    /// for updates, or Restart to update once a new version is ready.
    fn render_update_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let status = &self.update_status;
        let failed = matches!(status, UpdateStatus::Failed { .. });
        let action = if status.is_ready() {
            // A filled accent button, with the accent's hover rather than `button`'s, which would
            // put its white text on a pale background.
            button_frame("install-update", "Restart to update", theme)
                .bg(theme.accent)
                .border_color(theme.accent)
                .text_color(gpui::white())
                .hover(|button| {
                    button
                        .bg(theme.accent_hover)
                        .border_color(theme.accent_hover)
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.install_update(cx)))
                .child(
                    svg()
                        .path("icons/refresh-cw.svg")
                        .size(px(13.))
                        .text_color(gpui::white()),
                )
        } else {
            let busy = status.busy_label();
            let unavailable = matches!(status, UpdateStatus::Unavailable { .. });
            button(
                "check-for-updates",
                busy.unwrap_or("Check for updates"),
                None,
                busy.is_some() || unavailable,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| this.check_for_updates(cx)),
            )
        };
        row(theme)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.ink)
                            .child("Updates"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(if failed { theme.danger } else { theme.muted })
                            .child(status.message()),
                    ),
            )
            .child(action)
    }

    /// A setting that is on or off, with its name and what it does.
    fn toggle_row(
        &self,
        control: Control,
        name: &'static str,
        description: &'static str,
        checked: bool,
        available: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let disabled = !available || self.settings.busy.contains(&control);
        row(theme)
            .id(name)
            .when(!available, |row| row.opacity(0.6))
            .when(!disabled, |row| {
                row.hover(|row| row.bg(theme.row_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.change_setting(control, json!(!checked), cx)
                    }))
            })
            .child(label(name, description, theme))
            .child(checkbox(checked, disabled, theme))
    }
}

fn section(title: &'static str, theme: Theme) -> gpui::Div {
    div().flex().flex_col().gap(px(10.)).child(
        div()
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.ink)
            .child(title),
    )
}

fn row(theme: Theme) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(22.))
        .p(px(13.))
        .border_1()
        .border_color(theme.hairline_soft)
        .rounded(px(12.))
        .bg(theme.panel)
}

/// A name with a line of smaller text under it.
fn label(
    name: impl Into<SharedString>,
    description: impl Into<SharedString>,
    theme: Theme,
) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(name.into()),
        )
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(theme.muted)
                .child(description.into()),
        )
}

fn help(text: &'static str, theme: Theme) -> gpui::Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(theme.muted)
        .child(text)
}

pub(super) fn checkbox(checked: bool, disabled: bool, theme: Theme) -> gpui::Div {
    div()
        .size(px(18.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .when(checked, |checkbox| {
            checkbox.bg(theme.accent).child(
                svg()
                    .path("icons/check.svg")
                    .size(px(13.))
                    .text_color(theme.paper),
            )
        })
        .when(!checked, |checkbox| {
            checkbox
                .border_1()
                .border_color(theme.ink_soft)
                .bg(theme.paper)
        })
        .when(disabled, |checkbox| checkbox.opacity(0.6))
}

/// One option of a group, such as an appearance.
fn choice(
    id: impl Into<gpui::ElementId>,
    name: &'static str,
    icon: Option<&'static str>,
    selected: bool,
    disabled: bool,
    theme: Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(34.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .rounded(px(9.))
        .border_1()
        .text_size(px(13.))
        .when(selected, |choice| {
            choice
                .border_color(theme.accent)
                .bg(theme.row_selected)
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!selected, |choice| {
            choice
                .border_color(theme.hairline)
                .hover(|choice| choice.bg(theme.row_hover))
        })
        .when(disabled, |choice| choice.opacity(0.6))
        .children(icon.map(|icon| svg().path(icon).size(px(16.)).text_color(theme.ink_soft)))
        .child(name)
}

fn button(
    id: &'static str,
    name: &'static str,
    icon: Option<&'static str>,
    disabled: bool,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    button_frame(id, name, theme)
        .children(icon.map(|icon| svg().path(icon).size(px(13.)).text_color(theme.ink_soft)))
        .when(disabled, |button| button.opacity(0.5))
        .when(!disabled, |button| {
            button
                .hover(|button| button.bg(theme.field))
                .on_click(on_click)
        })
}

/// `button`'s shape and label, without its icon, hover or click.
fn button_frame(id: &'static str, name: &'static str, theme: Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(30.))
        .px(px(12.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme.hairline)
        .bg(theme.paper)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .child(name)
}

fn text_button(
    id: &'static str,
    name: &'static str,
    icon: Option<&'static str>,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded(px(7.))
        .text_size(px(12.))
        .text_color(theme.ink_soft)
        .hover(|button| button.bg(theme.field))
        .on_click(on_click)
        .child(name)
        .children(icon.map(|icon| svg().path(icon).size(px(12.)).text_color(theme.ink_soft)))
}

/// `formatPlan` in `SettingsDialog.tsx`.
fn format_plan(value: &str) -> String {
    let known = match value.to_lowercase().as_str() {
        "free" => Some("Free"),
        "personal" => Some("Personal"),
        "pro" => Some("Pro"),
        "professional" => Some("Professional"),
        "team" => Some("Team"),
        "business" => Some("Business"),
        "enterprise" => Some("Enterprise"),
        _ => None,
    };
    if let Some(name) = known {
        return name.to_string();
    }
    let mut spaced = String::with_capacity(value.len());
    let mut in_separator = false;
    for character in value.chars() {
        if character == '_' || character == '-' {
            if !in_separator {
                spaced.push(' ');
            }
            in_separator = true;
        } else {
            spaced.push(character);
            in_separator = false;
        }
    }
    let mut characters = spaced.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => spaced,
    }
}

/// `formatPlanOffer` in `SettingsDialog.tsx`.
fn format_plan_offer(max_members: u32, max_accounts: u32) -> String {
    let members = if max_members == 1 {
        "one member".to_string()
    } else {
        format!("{max_members} members")
    };
    let mailboxes = if max_accounts == 1 {
        "one connected mailbox".to_string()
    } else {
        format!("{max_accounts} connected mailboxes")
    };
    format!("Includes up to {mailboxes} for {members}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_plans_as_electron_does() {
        assert_eq!(format_plan("pro"), "Pro");
        assert_eq!(format_plan("ENTERPRISE"), "Enterprise");
        assert_eq!(format_plan("early_access--beta"), "Early access beta");
        assert_eq!(format_plan(""), "");
        assert_eq!(
            format_plan_offer(1, 1),
            "Includes up to one connected mailbox for one member."
        );
        assert_eq!(
            format_plan_offer(5, 10),
            "Includes up to 10 connected mailboxes for 5 members."
        );
    }

    #[test]
    fn reads_and_writes_each_control() {
        let mut bootstrap: Bootstrap = serde_json::from_value(json!({
            "desktopVersion": "1.0.0",
            "engine": { "version": "2.0.0", "storeFormat": 3 },
            "accounts": [],
            "unreadCount": 0,
            "draftCount": 0,
            "scheduledCount": 0,
            "preferences": {
                "appearance": "system",
                "dockBadge": true,
                "openNextAfterArchive": false,
                "blockRemoteImages": true,
                "imageRelay": false,
                "undoSendDelaySeconds": 10
            },
            "license": {
                "plan": "free",
                "maxMembers": 1,
                "maxAccounts": 1,
                "canUsePrivateImageRelay": false
            },
            "telemetry": { "enabled": true, "lockedByEnvironment": false },
            "folders": []
        }))
        .unwrap();
        for (control, value) in [
            (Control::Appearance, json!("dark")),
            (Control::DockBadge, json!(false)),
            (Control::OpenNextAfterArchive, json!(true)),
            (Control::BlockRemoteImages, json!(false)),
            (Control::ImageRelay, json!(true)),
            (Control::UndoSend, json!(30)),
            (Control::Telemetry, json!(false)),
        ] {
            control.write(&mut bootstrap, &value);
            assert_eq!(control.read(&bootstrap), value, "{control:?}");
        }
        Control::Telemetry.write(
            &mut bootstrap,
            &json!({ "enabled": true, "lockedByEnvironment": true }),
        );
        assert!(bootstrap.telemetry.enabled && bootstrap.telemetry.locked_by_environment);
    }
}
