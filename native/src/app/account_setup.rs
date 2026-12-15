//! Outlook and IMAP account setup, drawn over the window as the Electron renderer's
//! `AccountSetupDialog.tsx` is. Gmail needs no form: its sign-in starts at once (`accounts.rs`).
//!
//! Outlook first asks for a Microsoft Entra app if none is saved, then signs in through the
//! browser. IMAP asks for the mailbox's servers and password, and lists any folder warnings once it
//! connects. Either can reconnect an account that is already set up.

use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    HighlightStyle, MouseButton, ScrollHandle, SharedString, StyledText, Subscription, Window,
    actions, div, prelude::*, px, rgba, svg,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    bridge::Bridge,
    model::Account,
    text_field::{TextField, TextFieldEvent},
    theme::Theme,
};

actions!(account_setup, [CloseAccountSetup]);

/// The key context of the dialog. The mail window's shortcuts are off while it is open.
pub const KEY_CONTEXT: &str = "AccountSetup";

const ENTRA_APP_REGISTRATIONS_URL: &str =
    "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade";
const OUTLOOK_SETUP_GUIDE_URL: &str = "https://fluxmail.ai/docs/connect-outlook-to-mcp";

const DEFAULT_IMAP_PORT: u16 = 993;
const DEFAULT_SMTP_PORT: u16 = 587;

/// Hosts for providers whose server names don't follow `imap.<domain>` and `smtp.<domain>`, from
/// the Electron renderer's `imap-presets.ts`.
const KNOWN_HOSTS: [(&str, &str, &str); 9] = [
    ("icloud.com", "imap.mail.me.com", "smtp.mail.me.com"),
    ("me.com", "imap.mail.me.com", "smtp.mail.me.com"),
    ("mac.com", "imap.mail.me.com", "smtp.mail.me.com"),
    ("yahoo.com", "imap.mail.yahoo.com", "smtp.mail.yahoo.com"),
    ("ymail.com", "imap.mail.yahoo.com", "smtp.mail.yahoo.com"),
    ("aol.com", "imap.aol.com", "smtp.aol.com"),
    ("fastmail.com", "imap.fastmail.com", "smtp.fastmail.com"),
    ("gmx.com", "imap.gmx.com", "mail.gmx.com"),
    ("zoho.com", "imap.zoho.com", "smtp.zoho.com"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Outlook,
    Imap,
}

impl Provider {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "outlook" => Some(Provider::Outlook),
            "imap" => Some(Provider::Imap),
            _ => None,
        }
    }
}

pub enum AccountSetupEvent {
    /// The account connected, or reconnected, and the user has seen any warnings.
    Connected,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Security {
    Tls,
    Starttls,
}

impl Security {
    /// Ports 993 and 465 use TLS from the start. Other ports upgrade with STARTTLS.
    fn for_port(port: u16) -> Self {
        if port == 993 || port == 465 {
            Security::Tls
        } else {
            Security::Starttls
        }
    }
}

/// A text field of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    ClientId,
    TenantId,
    Email,
    Name,
    Password,
    ImapHost,
    ImapPort,
    SmtpHost,
    SmtpPort,
    ImapUser,
    SmtpUser,
    SmtpPassword,
}

impl Field {
    /// The name a demo step uses.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "client-id" => Field::ClientId,
            "tenant-id" => Field::TenantId,
            "email" => Field::Email,
            "name" => Field::Name,
            "password" => Field::Password,
            "imap-host" => Field::ImapHost,
            "imap-port" => Field::ImapPort,
            "smtp-host" => Field::SmtpHost,
            "smtp-port" => Field::SmtpPort,
            "imap-user" => Field::ImapUser,
            "smtp-user" => Field::SmtpUser,
            "smtp-password" => Field::SmtpPassword,
            _ => return None,
        })
    }

    fn secret(self) -> bool {
        matches!(self, Field::Password | Field::SmtpPassword)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OutlookSetup {
    configured: bool,
    editable: bool,
    redirect_uri: String,
}

#[derive(Debug, Deserialize)]
struct ServerSettings {
    host: String,
    port: u16,
    security: Security,
    user: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImapSettings {
    email: String,
    display_name: Option<String>,
    imap: ServerSettings,
    smtp: ServerSettings,
    separate_smtp_password: bool,
    save_sent: bool,
}

#[derive(Debug, Deserialize)]
struct ImapConnectResult {
    account: Account,
    warnings: Vec<String>,
}

pub struct AccountSetup {
    bridge: Arc<Bridge>,
    theme: Theme,
    provider: Provider,
    /// Set when reconnecting an account instead of adding one.
    reconnect: Option<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    fields: Vec<(Field, Entity<TextField>)>,
    error: Option<SharedString>,
    /// Signing in to Microsoft, or checking the IMAP connection.
    busy: bool,
    /// The saved Microsoft app, once it has loaded.
    outlook: Option<OutlookSetup>,
    /// Changing a Microsoft app that is already saved.
    editing: bool,
    /// Loading the saved IMAP settings to reconnect.
    loading: bool,
    imap_security: Security,
    smtp_security: Security,
    separate_smtp_password: bool,
    /// The saved account already has its own SMTP password, which a reconnection may keep.
    saved_separate_password: bool,
    save_sent: bool,
    show_advanced: bool,
    /// The user typed a server name, so a new address no longer suggests them.
    hosts_edited: bool,
    /// The address that connected and the warnings to show before closing.
    warnings: Option<(String, Vec<String>)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AccountSetupEvent> for AccountSetup {}

impl Focusable for AccountSetup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AccountSetup {
    pub fn new(
        bridge: Arc<Bridge>,
        theme: Theme,
        provider: Provider,
        reconnect: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let specs: &[(Field, &str)] = match provider {
            Provider::Outlook => &[
                (Field::ClientId, "00000000-0000-0000-0000-000000000000"),
                (Field::TenantId, ""),
            ],
            Provider::Imap => &[
                (Field::Email, "you@example.com"),
                (Field::Name, ""),
                (Field::Password, ""),
                (Field::ImapHost, "imap.example.com"),
                (Field::ImapPort, ""),
                (Field::SmtpHost, "smtp.example.com"),
                (Field::SmtpPort, ""),
                (Field::ImapUser, ""),
                (Field::SmtpUser, ""),
                (Field::SmtpPassword, ""),
            ],
        };
        let mut fields = Vec::new();
        let mut subscriptions = Vec::new();
        for &(name, placeholder) in specs {
            let field = cx.new(|cx| {
                let field = TextField::new(theme, cx).placeholder(placeholder);
                if name.secret() { field.masked() } else { field }
            });
            subscriptions.push(cx.subscribe_in(
                &field,
                window,
                move |this, _, event, window, cx| this.field_event(name, event, window, cx),
            ));
            fields.push((name, field));
        }
        let mut setup = Self {
            bridge,
            theme,
            provider,
            reconnect,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            fields,
            error: None,
            busy: false,
            outlook: None,
            editing: false,
            loading: false,
            imap_security: Security::for_port(DEFAULT_IMAP_PORT),
            smtp_security: Security::for_port(DEFAULT_SMTP_PORT),
            separate_smtp_password: false,
            saved_separate_password: false,
            save_sent: true,
            show_advanced: false,
            hosts_edited: false,
            warnings: None,
            _subscriptions: subscriptions,
        };
        match provider {
            Provider::Outlook => {
                setup.set_text(Field::TenantId, "common", window, cx);
                window.focus(&setup.focus, cx);
                setup.load_outlook(window, cx);
            }
            Provider::Imap => {
                setup.set_text(Field::ImapPort, &DEFAULT_IMAP_PORT.to_string(), window, cx);
                setup.set_text(Field::SmtpPort, &DEFAULT_SMTP_PORT.to_string(), window, cx);
                if setup.reconnect.is_some() {
                    window.focus(&setup.focus, cx);
                    setup.load_imap(window, cx);
                } else {
                    setup.focus_field(Field::Email, window, cx);
                }
            }
        }
        setup
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        for (_, field) in &self.fields {
            field.update(cx, |field, cx| field.set_theme(theme, cx));
        }
        cx.notify();
    }

    pub fn title(&self) -> &'static str {
        match (self.provider, self.reconnect.is_some()) {
            (Provider::Outlook, false) => "Connect Outlook",
            (Provider::Outlook, true) => "Reconnect Outlook",
            (Provider::Imap, false) => "Connect IMAP account",
            (Provider::Imap, true) => "Reconnect IMAP account",
        }
    }

    fn field(&self, name: Field) -> &Entity<TextField> {
        &self
            .fields
            .iter()
            .find(|(field, _)| *field == name)
            .expect("the dialog has a field for each name it uses")
            .1
    }

    fn text(&self, name: Field, cx: &App) -> String {
        self.field(name).read(cx).text().to_string()
    }

    fn set_text(&self, name: Field, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.field(name)
            .update(cx, |field, cx| field.set_text(text, window, cx));
    }

    fn focus_field(&self, name: Field, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.field(name).focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// The fields on screen, in the order Tab moves through them.
    fn visible_fields(&self) -> Vec<Field> {
        match self.provider {
            Provider::Outlook if self.outlook_form() => vec![Field::ClientId, Field::TenantId],
            Provider::Outlook => Vec::new(),
            Provider::Imap if self.loading || self.warnings.is_some() => Vec::new(),
            Provider::Imap => {
                let mut fields = vec![
                    Field::Email,
                    Field::Name,
                    Field::Password,
                    Field::ImapHost,
                    Field::ImapPort,
                    Field::SmtpHost,
                    Field::SmtpPort,
                ];
                if self.show_advanced {
                    fields.extend([Field::ImapUser, Field::SmtpUser]);
                    if self.separate_smtp_password {
                        fields.push(Field::SmtpPassword);
                    }
                }
                if self.reconnect.is_some() {
                    // The address of an account being reconnected can't change.
                    fields.retain(|field| *field != Field::Email);
                }
                fields
            }
        }
    }

    /// The Microsoft app form shows until an app is saved, and while the user changes it.
    fn outlook_form(&self) -> bool {
        self.outlook
            .as_ref()
            .is_some_and(|setup| !setup.configured || self.editing)
    }

    fn field_event(
        &mut self,
        name: Field,
        event: &TextFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextFieldEvent::Submit(_) => self.submit(window, cx),
            TextFieldEvent::Cancel => self.close(&CloseAccountSetup, window, cx),
            TextFieldEvent::Tab => {
                let fields = self.visible_fields();
                if let Some(index) = fields.iter().position(|field| *field == name) {
                    self.focus_field(fields[(index + 1) % fields.len()], window, cx);
                }
            }
            TextFieldEvent::Changed => {
                self.error = None;
                match name {
                    Field::Email if !self.hosts_edited => {
                        if let Some((imap, smtp)) = suggest_hosts(&self.text(Field::Email, cx)) {
                            self.set_text(Field::ImapHost, &imap, window, cx);
                            self.set_text(Field::SmtpHost, &smtp, window, cx);
                        }
                    }
                    Field::ImapHost | Field::SmtpHost => self.hosts_edited = true,
                    // Editing a port resets security to that port's usual mode, which the user
                    // can still change.
                    Field::ImapPort => {
                        self.imap_security =
                            port_security(&self.text(Field::ImapPort, cx), self.imap_security)
                    }
                    Field::SmtpPort => {
                        self.smtp_security =
                            port_security(&self.text(Field::SmtpPort, cx), self.smtp_security)
                    }
                    _ => {}
                }
                cx.notify();
            }
            TextFieldEvent::Up
            | TextFieldEvent::Down
            | TextFieldEvent::Click
            | TextFieldEvent::SubmitBack => {}
        }
    }

    pub fn close(&mut self, _: &CloseAccountSetup, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AccountSetupEvent::Closed);
    }

    /// Enter in a field: saves the Microsoft app, or connects the IMAP account.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.provider {
            Provider::Outlook if self.outlook_form() => self.save_app(window, cx),
            Provider::Outlook => {}
            Provider::Imap => self.connect_imap(window, cx),
        }
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        for (_, field) in &self.fields {
            field.update(cx, |field, cx| field.set_disabled(busy, cx));
        }
        if self.reconnect.is_some() && self.provider == Provider::Imap {
            self.field(Field::Email)
                .update(cx, |field, cx| field.set_disabled(true, cx));
        }
        cx.notify();
    }

    fn load_outlook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = self
            .bridge
            .request::<OutlookSetup>("fluxmail:accounts:outlook-setup", Value::Null);
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(setup) => {
                        let configured = setup.configured;
                        this.outlook = Some(setup);
                        if configured {
                            // Sign-in starts once, when the dialog opens with an app saved.
                            this.sign_in(window, cx);
                        } else {
                            this.focus_field(Field::ClientId, window, cx);
                        }
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Signs in to Microsoft in the browser, which can take minutes.
    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.error = None;
        self.set_busy(true, cx);
        let request = match &self.reconnect {
            Some(account_id) => self
                .bridge
                .request::<Account>("fluxmail:accounts:reconnect", json!(account_id)),
            None => self
                .bridge
                .request::<Account>("fluxmail:accounts:connect", json!("outlook")),
        };
        log::debug!("signing in to Microsoft");
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                this.set_busy(false, cx);
                match result {
                    Ok(_) => {
                        log::debug!("connected an account");
                        cx.emit(AccountSetupEvent::Connected);
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
            })
            .ok();
        })
        .detach();
    }

    fn save_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let client_id = self.text(Field::ClientId, cx).trim().to_string();
        if self.busy || client_id.is_empty() {
            return;
        }
        let tenant_id = match self.text(Field::TenantId, cx).trim() {
            "" => "common".to_string(),
            tenant => tenant.to_string(),
        };
        self.error = None;
        let request = self.bridge.request::<OutlookSetup>(
            "fluxmail:accounts:outlook-configure",
            json!({ "clientId": client_id, "tenantId": tenant_id }),
        );
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(setup) => {
                    this.outlook = Some(setup);
                    this.editing = false;
                    window.focus(&this.focus, cx);
                    this.sign_in(window, cx);
                }
                Err(error) => {
                    this.error = Some(error.to_string().into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn edit_app(&mut self, editing: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = editing;
        self.error = None;
        if editing {
            self.focus_field(Field::ClientId, window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Fills the form from the account's saved settings. Passwords stay blank, which keeps them.
    fn load_imap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account_id) = self.reconnect.clone() else {
            return;
        };
        self.loading = true;
        let request = self
            .bridge
            .request::<ImapSettings>("fluxmail:accounts:imap-settings", json!(account_id));
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Ok(settings) => {
                        this.hosts_edited = true;
                        this.show_advanced =
                            !settings.imap.user.eq_ignore_ascii_case(&settings.email)
                                || settings.smtp.user != settings.imap.user
                                || settings.separate_smtp_password;
                        let texts = [
                            (Field::Email, settings.email.as_str()),
                            (Field::Name, settings.display_name.as_deref().unwrap_or("")),
                            (Field::ImapHost, &settings.imap.host),
                            (Field::ImapPort, &settings.imap.port.to_string()),
                            (Field::ImapUser, &settings.imap.user),
                            (Field::SmtpHost, &settings.smtp.host),
                            (Field::SmtpPort, &settings.smtp.port.to_string()),
                            (Field::SmtpUser, &settings.smtp.user),
                        ];
                        for (field, text) in texts {
                            this.set_text(field, text, window, cx);
                        }
                        this.imap_security = settings.imap.security;
                        this.smtp_security = settings.smtp.security;
                        this.separate_smtp_password = settings.separate_smtp_password;
                        this.saved_separate_password = settings.separate_smtp_password;
                        this.save_sent = settings.save_sent;
                        this.set_busy(false, cx);
                        this.focus_field(Field::Password, window, cx);
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The fields a connection can't go without, in the order the form shows them.
    fn required_fields(&self) -> Vec<Field> {
        let mut required = vec![Field::Email];
        if self.reconnect.is_none() {
            required.push(Field::Password);
        }
        required.extend([
            Field::ImapHost,
            Field::ImapPort,
            Field::SmtpHost,
            Field::SmtpPort,
        ]);
        if self.show_advanced
            && self.separate_smtp_password
            && !(self.reconnect.is_some() && self.saved_separate_password)
        {
            required.push(Field::SmtpPassword);
        }
        required
    }

    fn connect_imap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.loading || self.warnings.is_some() {
            return;
        }
        // The Electron form's fields are `required`, so it won't submit with one empty.
        if let Some(empty) = self
            .required_fields()
            .into_iter()
            .find(|field| self.text(*field, cx).trim().is_empty())
        {
            self.error = Some("Fill in every required field.".into());
            self.focus_field(empty, window, cx);
            cx.notify();
            return;
        }
        let input = match self.imap_input(cx) {
            Ok(input) => input,
            Err(message) => {
                self.error = Some(message.into());
                cx.notify();
                return;
            }
        };
        self.error = None;
        self.set_busy(true, cx);
        let request = self
            .bridge
            .request::<ImapConnectResult>("fluxmail:accounts:connect-imap", input);
        log::debug!("checking the IMAP connection");
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            this.update_in(cx, |this, window, cx| {
                this.set_busy(false, cx);
                match result {
                    Ok(result) if result.warnings.is_empty() => {
                        log::debug!("connected an account");
                        cx.emit(AccountSetupEvent::Connected);
                    }
                    Ok(result) => {
                        log::debug!(
                            "connected {} with {} warnings",
                            result.account.email,
                            result.warnings.len()
                        );
                        this.warnings = Some((result.account.email, result.warnings));
                        window.focus(&this.focus, cx);
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The `ImapConnectInput` the form describes, as `ImapSetupStep` builds it.
    fn imap_input(&self, cx: &App) -> Result<Value, &'static str> {
        let (Some(imap_port), Some(smtp_port)) = (
            parse_port(&self.text(Field::ImapPort, cx)),
            parse_port(&self.text(Field::SmtpPort, cx)),
        ) else {
            return Err("Enter a port number between 1 and 65535.");
        };
        let email = self.text(Field::Email, cx).trim().to_string();
        let imap_user = match self.text(Field::ImapUser, cx).trim() {
            "" => email.clone(),
            user => user.to_string(),
        };
        let smtp_user = match self.text(Field::SmtpUser, cx).trim() {
            "" => imap_user.clone(),
            user => user.to_string(),
        };
        let password = self.text(Field::Password, cx);
        let smtp_password = self.text(Field::SmtpPassword, cx);
        let mut imap = json!({
            "host": self.text(Field::ImapHost, cx).trim(),
            "port": imap_port,
            "security": self.imap_security,
            "user": imap_user,
        });
        if !password.is_empty() {
            imap["password"] = json!(password);
        }
        let mut smtp = json!({
            "host": self.text(Field::SmtpHost, cx).trim(),
            "port": smtp_port,
            "security": self.smtp_security,
            "user": smtp_user,
        });
        if self.separate_smtp_password && !smtp_password.is_empty() {
            smtp["password"] = json!(smtp_password);
        }
        let mut input = json!({
            "email": email,
            "imap": imap,
            "smtp": smtp,
            "separateSmtpPassword": self.separate_smtp_password,
            "saveSent": self.save_sent,
        });
        let name = self.text(Field::Name, cx);
        if !name.trim().is_empty() {
            input["displayName"] = json!(name.trim());
        }
        if let Some(account_id) = &self.reconnect {
            input["reconnectAccountId"] = json!(account_id);
        }
        Ok(input)
    }

    fn open_external(&self, url: &'static str, cx: &mut Context<Self>) {
        let request = self
            .bridge
            .request::<Value>("fluxmail:system:open-external", json!(url));
        cx.spawn(async move |_, _| {
            if let Err(error) = request.await {
                log::warn!("could not open a link: {error:#}");
            }
        })
        .detach();
    }

    /// Sets a field as if typed, for demos.
    pub fn demo_field(
        &mut self,
        name: Field,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fields.iter().all(|(field, _)| *field != name) {
            log::warn!("this dialog has no {name:?} field");
            return;
        }
        self.set_text(name, text, window, cx);
        self.field_event(name, &TextFieldEvent::Changed, window, cx);
    }

    /// Clicks a button or checkbox by name, for demos.
    pub fn demo_click(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "submit" => self.submit(window, cx),
            "try-again" => self.sign_in(window, cx),
            "change-app" => self.edit_app(true, window, cx),
            "cancel-app" => self.edit_app(false, window, cx),
            "done" => cx.emit(AccountSetupEvent::Connected),
            "advanced" => self.show_advanced = true,
            "save-sent" => self.save_sent = !self.save_sent,
            "separate-password" => self.separate_smtp_password = !self.separate_smtp_password,
            "imap-tls" => self.imap_security = Security::Tls,
            "imap-starttls" => self.imap_security = Security::Starttls,
            "smtp-tls" => self.smtp_security = Security::Tls,
            "smtp-starttls" => self.smtp_security = Security::Starttls,
            _ => log::warn!("the dialog has no {name} control"),
        }
        cx.notify();
    }

    /// Logs what the dialog shows, for demos. Passwords are logged by length only.
    pub fn demo_summary(&self, cx: &App) -> String {
        let fields: Vec<String> = self
            .visible_fields()
            .into_iter()
            .map(|name| {
                let text = self.text(name, cx);
                if name.secret() {
                    format!("{name:?}=<{} characters>", text.chars().count())
                } else {
                    format!("{name:?}={text:?}")
                }
            })
            .collect();
        format!(
            "{:?}: busy {}, loading {}, error {:?}, outlook {:?}, editing {}, security {:?}/{:?}, \
             save sent {}, advanced {}, separate password {}, warnings {:?}, fields [{}]",
            self.title(),
            self.busy,
            self.loading,
            self.error.as_ref().map(|error| error.to_string()),
            self.outlook.as_ref().map(|setup| (
                setup.configured,
                setup.editable,
                setup.redirect_uri.clone()
            )),
            self.editing,
            self.imap_security,
            self.smtp_security,
            self.save_sent,
            self.show_advanced,
            self.separate_smtp_password,
            self.warnings,
            fields.join(", ")
        )
    }
}

impl Render for AccountSetup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let backdrop = if theme.dark {
            rgba(0x0000008f)
        } else {
            rgba(0x191b1857)
        };
        let max_height = window.viewport_size().height - px(80.);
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
                    .child(self.title()),
            )
            .child(super::icon_button(
                "close-account-setup",
                "icons/x.svg",
                theme.ink_soft,
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close(&CloseAccountSetup, window, cx)
                }),
            ));
        let body = match self.provider {
            Provider::Outlook => self.render_outlook(cx),
            Provider::Imap => self.render_imap(cx),
        };
        div()
            .id("account-setup-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(backdrop)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close(&CloseAccountSetup, window, cx)),
            )
            .child(super::titlebar_drag(
                "account-setup-titlebar-drag",
                window,
                cx,
            ))
            .child(
                div()
                    .id("account-setup")
                    .key_context(KEY_CONTEXT)
                    .track_focus(&self.focus)
                    .on_action(cx.listener(Self::close))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .w(px(520.))
                    .max_h(max_height)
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
                    .child(
                        super::scrollbar::with_scrollbar(
                            "account-setup-scrollbar",
                            div()
                                .id("account-setup-content")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
                                .px(px(22.))
                                .pt(px(4.))
                                .pb(px(24.))
                                .flex()
                                .flex_col()
                                .gap(px(14.))
                                .child(body),
                            &self.scroll,
                            theme.muted,
                            window,
                            cx,
                        )
                        .flex_1()
                        .min_h_0(),
                    ),
            )
    }
}

impl AccountSetup {
    fn render_outlook(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(setup) = &self.outlook else {
            return match &self.error {
                Some(error) => error_text(error.clone(), theme).into_any_element(),
                None => help("Loading...", theme).into_any_element(),
            };
        };
        if !setup.configured || self.editing {
            let can_save = !self.busy && !self.text(Field::ClientId, cx).trim().is_empty();
            let steps = div()
                .pl(px(4.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_size(px(13.))
                .line_height(px(19.))
                .text_color(theme.ink_soft)
                .child(step(
                    1,
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .child(link(
                            "entra",
                            "Register an app in Microsoft Entra",
                            true,
                            theme,
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_external(ENTRA_APP_REGISTRATIONS_URL, cx)
                            }),
                        ))
                        .child(". Under Supported account types, choose who can sign in."),
                ))
                .child(step(
                    2,
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(strong(
                            "Under Authentication, add the Mobile and desktop applications \
                             platform with this redirect URI:",
                            "Mobile and desktop applications",
                            theme,
                        ))
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(4.))
                                .border_1()
                                .border_color(theme.hairline_soft)
                                .rounded(px(7.))
                                .bg(theme.field)
                                .text_color(theme.ink)
                                .font_family("Menlo")
                                .text_size(px(12.))
                                .child(setup.redirect_uri.clone()),
                        ),
                ))
                .child(step(
                    3,
                    strong(
                        "Turn on Allow public client flows. No client secret is needed.",
                        "Allow public client flows",
                        theme,
                    ),
                ))
                .child(step(
                    4,
                    div().child("Paste the app's Application (client) ID below."),
                ));
            return div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(help(
                    "Outlook sign-in uses a Microsoft Entra app that you register once. Fluxmail \
                     stores it with your other Fluxmail settings, so the CLI and MCP server use it \
                     too.",
                    theme,
                ))
                .child(steps)
                .child(self.labelled(Field::ClientId, "Application (client) ID", None))
                .child(self.labelled(
                    Field::TenantId,
                    "Directory (tenant) ID",
                    Some(
                        "Use common for both personal and work accounts, or enter your \
                         organization's tenant ID.",
                    ),
                ))
                .children(self.error.clone().map(|error| error_text(error, theme)))
                .child(
                    actions_row()
                        .child(div().flex_1().child(link(
                            "setup-guide",
                            "Setup guide",
                            true,
                            theme,
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_external(OUTLOOK_SETUP_GUIDE_URL, cx)
                            }),
                        )))
                        .when(setup.configured, |row| {
                            row.child(text_button(
                                "cancel-app",
                                "Cancel",
                                theme,
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.edit_app(false, window, cx)
                                }),
                            ))
                        })
                        .child(primary_button(
                            "save-app",
                            if self.busy {
                                "Waiting for Microsoft..."
                            } else {
                                "Save and sign in"
                            },
                            !can_save,
                            theme,
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.save_app(window, cx)
                            }),
                        )),
                )
                .into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(help(
                if self.busy {
                    "Finish signing in to Microsoft in your browser, then return to Fluxmail."
                } else {
                    "Sign in to Microsoft in your browser to connect your mailbox."
                },
                theme,
            ))
            .children(self.error.clone().map(|error| error_text(error, theme)))
            .child(
                actions_row()
                    .when(setup.editable && !self.busy, |row| {
                        row.child(text_button(
                            "change-app",
                            "Change Microsoft app",
                            theme,
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.edit_app(true, window, cx)
                            }),
                        ))
                    })
                    .child(primary_button(
                        "try-again",
                        if self.busy {
                            "Waiting for Microsoft..."
                        } else {
                            "Try again"
                        },
                        self.busy,
                        theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| this.sign_in(window, cx)),
                    )),
            )
            .into_any_element()
    }

    fn render_imap(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        if let Some((email, warnings)) = &self.warnings {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.accent_deep)
                        .child(format!("Connected {email}.")),
                )
                .child(help(
                    "Fluxmail found some folders that need attention:",
                    theme,
                ))
                .child(
                    div()
                        .pl(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .text_size(px(13.))
                        .text_color(theme.ink_soft)
                        .children(warnings.iter().map(|warning| format!("•  {warning}"))),
                )
                .child(actions_row().child(primary_button(
                    "done",
                    "Done",
                    false,
                    theme,
                    cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(AccountSetupEvent::Connected)),
                )))
                .into_any_element();
        }
        if self.loading {
            return help("Loading...", theme).into_any_element();
        }
        let reconnecting = self.reconnect.is_some();
        let keep_password = reconnecting.then_some("Leave blank to keep the saved password.");
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(help(
                "Connect any mailbox that supports IMAP and SMTP. Many providers, including \
                 iCloud, Yahoo, and Gmail, need an app-specific password instead of your normal \
                 password.",
                theme,
            ))
            .child(self.labelled(Field::Email, "Email address", None))
            .child(self.labelled(
                Field::Name,
                "Name",
                Some("Shown to people you send mail to."),
            ))
            .child(self.labelled(Field::Password, "Password", keep_password))
            .child(self.server_row("imap", Field::ImapHost, Field::ImapPort, cx))
            .child(self.server_row("smtp", Field::SmtpHost, Field::SmtpPort, cx))
            .child(note(
                "Security changes to match the port: 993 and 465 use TLS, other ports use \
                 STARTTLS.",
                theme,
            ))
            .child(self.checkbox_row(
                "save-sent",
                "Save a copy of sent mail in the Sent folder",
                self.save_sent,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.save_sent = !this.save_sent;
                    cx.notify();
                }),
            ))
            .child(note(
                "Turn this off if your provider already saves the mail you send, or you will see \
                 each message twice.",
                theme,
            ));
        if self.show_advanced {
            form = form
                .child(self.labelled(
                    Field::ImapUser,
                    "IMAP username",
                    Some("Leave blank to use the email address."),
                ))
                .child(self.labelled(
                    Field::SmtpUser,
                    "SMTP username",
                    Some("Leave blank to use the IMAP username."),
                ))
                .child(self.checkbox_row(
                    "separate-password",
                    "Use a different password for SMTP",
                    self.separate_smtp_password,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.separate_smtp_password = !this.separate_smtp_password;
                        this.error = None;
                        cx.notify();
                    }),
                ))
                .when(self.separate_smtp_password, |form| {
                    form.child(self.labelled(
                        Field::SmtpPassword,
                        "SMTP password",
                        keep_password.filter(|_| self.saved_separate_password),
                    ))
                });
        } else {
            form = form.child(div().flex().child(link(
                "advanced",
                "Use different usernames or passwords",
                false,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.show_advanced = true;
                    cx.notify();
                }),
            )));
        }
        form.children(self.error.clone().map(|error| error_text(error, theme)))
            .child(actions_row().child(primary_button(
                "connect",
                match (self.busy, reconnecting) {
                    (true, _) => "Checking connection...",
                    (false, true) => "Reconnect",
                    (false, false) => "Connect",
                },
                self.busy,
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| this.connect_imap(window, cx)),
            )))
            .into_any_element()
    }

    /// A field with its label above and any help below.
    fn labelled(&self, name: Field, label: &'static str, help: Option<&'static str>) -> gpui::Div {
        let theme = self.theme;
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(field_label(label, theme))
            .child(self.field(name).clone())
            .children(help.map(|help| note(help, theme)))
    }

    /// A server's host, port and security, side by side.
    fn server_row(
        &self,
        id: &'static str,
        host: Field,
        port: Field,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = self.theme;
        let imap = id == "imap";
        let security = if imap {
            self.imap_security
        } else {
            self.smtp_security
        };
        let options =
            [(Security::Tls, "TLS"), (Security::Starttls, "STARTTLS")].map(|(value, name)| {
                let selected = security == value;
                div()
                    .id(SharedString::from(format!("{id}-{name}")))
                    .flex_1()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .text_size(px(12.))
                    .when(selected, |option| {
                        option
                            .bg(theme.paper)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.ink)
                            .shadow_sm()
                    })
                    .when(!selected, |option| option.text_color(theme.muted))
                    .when(!selected && !self.busy, |option| {
                        option.hover(|option| option.text_color(theme.ink))
                    })
                    .when(!self.busy, |option| {
                        option.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if imap {
                                this.imap_security = value;
                            } else {
                                this.smtp_security = value;
                            }
                            cx.notify();
                        }))
                    })
                    .child(name)
            });
        div()
            .flex()
            .gap(px(8.))
            .child(self.labelled(host, if imap { "IMAP server" } else { "SMTP server" }, None))
            .child(self.labelled(port, "Port", None).flex_none().w(px(84.)))
            .child(
                div()
                    .flex_none()
                    .w(px(150.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(field_label("Security", theme))
                    .child(
                        div()
                            .p(px(2.))
                            .flex()
                            .rounded(px(9.))
                            .bg(theme.field)
                            .when(self.busy, |group| group.opacity(0.6))
                            .children(options),
                    ),
            )
    }

    fn checkbox_row(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(theme.ink_soft)
            .child(super::settings::checkbox(checked, self.busy, theme))
            .child(label)
            .when(!self.busy, |row| {
                row.hover(|row| row.text_color(theme.ink))
                    .on_click(on_click)
            })
    }
}

fn help(text: &'static str, theme: Theme) -> gpui::Div {
    div()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(theme.muted)
        .child(text)
}

fn note(text: &'static str, theme: Theme) -> gpui::Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(theme.muted)
        .child(text)
}

fn field_label(text: &'static str, theme: Theme) -> gpui::Div {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight(620.))
        .text_color(theme.ink_soft)
        .child(text)
}

fn error_text(message: SharedString, theme: Theme) -> gpui::Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(theme.danger)
        .child(message)
}

/// A numbered setup step.
fn step(number: usize, content: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .gap(px(6.))
        .child(div().flex_none().w(px(16.)).child(format!("{number}.")))
        .child(div().flex_1().min_w_0().child(content))
}

/// `text` with `bold` in it set in the ink color and a heavier weight, like the `<strong>` there.
fn strong(text: &'static str, bold: &'static str, theme: Theme) -> StyledText {
    let start = text.find(bold).unwrap_or(0);
    StyledText::new(text).with_highlights([(
        start..start + bold.len(),
        HighlightStyle {
            color: Some(theme.ink.into()),
            font_weight: Some(FontWeight(620.)),
            ..Default::default()
        },
    )])
}

fn actions_row() -> gpui::Div {
    div()
        .mt(px(6.))
        .flex()
        .items_center()
        .justify_end()
        .gap(px(12.))
}

/// A button drawn as a link. An `external` one opens a page in the browser and shows an arrow.
fn link(
    id: &'static str,
    name: &'static str,
    external: bool,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(3.))
        .text_color(theme.accent_deep)
        .hover(|link| link.underline())
        // Only a link to a web page shows the pointing hand, as hyperlinks do on macOS. Every
        // other control keeps the arrow.
        .when(external, |link| link.cursor_pointer())
        .on_click(on_click)
        .child(name)
        .when(external, |link| {
            link.child(
                svg()
                    .path("icons/external-link.svg")
                    .size(px(12.))
                    .text_color(theme.accent_deep),
            )
        })
}

fn text_button(
    id: &'static str,
    name: &'static str,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.accent_deep)
        .hover(|button| button.underline())
        .on_click(on_click)
        .child(name)
}

/// The Electron app's `.primary-button`.
pub(super) fn primary_button(
    id: &'static str,
    name: &'static str,
    disabled: bool,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(37.))
        .px(px(16.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .rounded(px(9.))
        .bg(theme.accent)
        .text_color(gpui::white())
        .text_size(px(13.))
        .font_weight(FontWeight(650.))
        .child(name)
        .when(disabled, |button| button.opacity(0.52))
        .when(!disabled, |button| {
            button
                .hover(|button| button.bg(theme.accent_hover).shadow_md())
                .on_click(on_click)
        })
}

/// Suggested server hosts for a mailbox address, or `None` until it has a domain, as the
/// Electron renderer's `suggestImapHosts` returns them.
fn suggest_hosts(email: &str) -> Option<(String, String)> {
    let email = email.trim().to_lowercase();
    let domain = email.split('@').nth(1)?;
    let labels: Vec<&str> = domain.split('.').collect();
    let valid = labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
    if !valid {
        return None;
    }
    Some(
        match KNOWN_HOSTS.iter().find(|(known, _, _)| *known == domain) {
            Some((_, imap, smtp)) => (imap.to_string(), smtp.to_string()),
            None => (format!("imap.{domain}"), format!("smtp.{domain}")),
        },
    )
}

/// A port from 1 to 65535, as `Number(text)` reads it in the Electron form.
fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|port| *port >= 1)
}

fn port_security(text: &str, current: Security) -> Security {
    parse_port(text).map_or(current, Security::for_port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_hosts_as_electron_does() {
        assert_eq!(
            suggest_hosts("Me@iCloud.com"),
            Some(("imap.mail.me.com".into(), "smtp.mail.me.com".into()))
        );
        assert_eq!(
            suggest_hosts("ann@example.org"),
            Some(("imap.example.org".into(), "smtp.example.org".into()))
        );
        assert_eq!(
            suggest_hosts("a@gmx.com"),
            Some(("imap.gmx.com".into(), "mail.gmx.com".into()))
        );
        assert_eq!(suggest_hosts("ann@"), None);
        assert_eq!(suggest_hosts("ann@localhost"), None);
        assert_eq!(suggest_hosts("ann@exa mple.com"), None);
        assert_eq!(suggest_hosts("ann"), None);
    }

    #[test]
    fn sets_security_from_the_port() {
        assert_eq!(port_security("993", Security::Starttls), Security::Tls);
        assert_eq!(port_security("465", Security::Starttls), Security::Tls);
        assert_eq!(port_security("587", Security::Tls), Security::Starttls);
        assert_eq!(port_security("", Security::Tls), Security::Tls);
        assert_eq!(
            port_security("70000", Security::Starttls),
            Security::Starttls
        );
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port(" 143 "), Some(143));
    }
}
