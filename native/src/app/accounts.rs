//! Connecting, reconnecting and removing accounts, and the first-run screen, as the Electron
//! renderer's `Onboarding.tsx` and the accounts section of `SettingsDialog.tsx` do them.
//!
//! Gmail signs in through the browser at once. Outlook and IMAP open the setup dialog in
//! `account_setup.rs`. With no account, the window shows only the onboarding screen, which stays
//! while a setup dialog opened from it is open, so a first account's folder warnings show before
//! the mailbox does.

use gpui::{
    AnyElement, ClickEvent, Context, Entity, SharedString, Subscription, Window, div, img,
    prelude::*, px,
};
use serde_json::{Value, json};

use super::{
    MailWindow,
    account_setup::{AccountSetup, AccountSetupEvent, Provider, primary_button},
    secondary_button,
};
use crate::model::Account;

pub(super) struct OpenSetup {
    pub dialog: Entity<AccountSetup>,
    /// Opened from the onboarding screen, which stays until the dialog closes.
    from_onboarding: bool,
    _events: Subscription,
}

impl MailWindow {
    /// Whether the window shows the onboarding screen instead of the mailbox.
    pub(super) fn onboarding(&self) -> bool {
        self.bootstrap
            .as_ref()
            .is_some_and(|bootstrap| bootstrap.accounts.is_empty())
            || self
                .account_setup
                .as_ref()
                .is_some_and(|setup| setup.from_onboarding)
    }

    /// Signs in to Google in the browser, to add a Gmail account or reconnect one.
    pub(super) fn connect_gmail(&mut self, reconnect: Option<String>, cx: &mut Context<Self>) {
        if self.connecting {
            return;
        }
        self.connecting = true;
        self.onboarding_error = None;
        let from_onboarding = self.onboarding();
        let request = match &reconnect {
            Some(account_id) => self
                .bridge
                .request::<Account>("fluxmail:accounts:reconnect", json!(account_id)),
            None => self
                .bridge
                .request::<Account>("fluxmail:accounts:connect", json!("gmail")),
        };
        log::debug!("signing in to Google");
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                this.connecting = false;
                match result {
                    Ok(_) => {
                        log::debug!("connected an account");
                        this.account_connected(cx);
                    }
                    Err(error) if from_onboarding => {
                        this.onboarding_error = Some(error.to_string().into())
                    }
                    Err(error) => this.show_toast(error.to_string(), None, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Loads the list again as if just opened, as the Electron app does when an account is added,
    /// so the open mailbox syncs the accounts it already had too.
    fn account_connected(&mut self, cx: &mut Context<Self>) {
        self.load_bootstrap(false, cx);
        self.load_threads(true, false, cx);
    }

    /// Opens the Outlook or IMAP setup dialog, to add an account or reconnect `reconnect`.
    pub(super) fn open_account_setup(
        &mut self,
        provider: Provider,
        reconnect: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.account_setup.is_some() {
            return;
        }
        self.onboarding_error = None;
        let from_onboarding = self.onboarding();
        let bridge = self.bridge.clone();
        let theme = self.theme;
        let dialog = cx.new(|cx| AccountSetup::new(bridge, theme, provider, reconnect, window, cx));
        let events = cx.subscribe_in(&dialog, window, |this, _, event, window, cx| {
            this.account_setup_event(event, window, cx)
        });
        log::debug!("account setup opened: {}", dialog.read(cx).title());
        self.account_setup = Some(OpenSetup {
            dialog,
            from_onboarding,
            _events: events,
        });
        cx.notify();
    }

    fn account_setup_event(
        &mut self,
        event: &AccountSetupEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AccountSetupEvent::Connected => self.account_connected(cx),
            AccountSetupEvent::Closed => log::debug!("account setup closed"),
        }
        self.account_setup = None;
        self.focus_after_dialog(window, cx);
        cx.notify();
    }

    /// Settings, if it is open behind, or the window.
    fn focus_after_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open() && !self.onboarding() {
            self.focus_settings(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    /// Gmail signs in again at once. Outlook and IMAP open their dialog.
    pub(super) fn reconnect_account(
        &mut self,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match Provider::from_name(&account.provider) {
            Some(provider) => {
                self.open_account_setup(provider, Some(account.id.clone()), window, cx)
            }
            None => self.connect_gmail(Some(account.id.clone()), cx),
        }
    }

    /// Asks before removing the account, as the Electron app does.
    pub(super) fn remove_account(
        &mut self,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = self.ask(
            &format!("Remove {} from Fluxmail?", account.email),
            &["Remove", "Cancel"],
            window,
            cx,
        );
        let account_id = account.id.clone();
        let bridge = self.bridge.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Some(0) {
                return;
            }
            let result = bridge
                .request::<Value>("fluxmail:accounts:remove", json!(account_id))
                .await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(_) => {
                    log::debug!("account removed");
                    if let Some(bootstrap) = &mut this.bootstrap {
                        bootstrap
                            .accounts
                            .retain(|account| account.id != account_id);
                    }
                    this.close_removed_accounts(cx);
                    if this.forget_removed_account() {
                        this.start_list(cx);
                    }
                    if this.onboarding() {
                        window.focus(&this.focus, cx);
                    }
                    cx.notify();
                }
                Err(error) => this.show_toast(error.to_string(), None, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Closes the open conversation, and drops its draft or reply unsaved, once its account is
    /// gone: there is nowhere left to save them. With no account left, Settings closes too, since
    /// the first-run screen takes the window's place.
    pub(super) fn close_removed_accounts(&mut self, cx: &mut Context<Self>) {
        let no_accounts = self
            .bootstrap
            .as_ref()
            .is_some_and(|bootstrap| bootstrap.accounts.is_empty());
        if no_accounts && self.settings_open() {
            self.hide_settings(cx);
        }
        let Some(bootstrap) = &self.bootstrap else {
            return;
        };
        let Some(account_id) = self.open_account_id() else {
            return;
        };
        if bootstrap
            .accounts
            .iter()
            .any(|account| account.id == account_id)
        {
            return;
        }
        log::debug!("the open conversation's account is gone");
        self.draft = None;
        self.after_draft = None;
        self.reply = None;
        // Anything waiting on the draft won't run, so a quit in progress ends.
        crate::termination::stay(cx);
        self.close_thread(cx);
    }

    /// The first-run screen: the brand, a button for each kind of account, and any error.
    pub(super) fn render_onboarding(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let connecting = self.connecting;
        let wide =
            |button: gpui::Stateful<gpui::Div>| button.w(px(340.)).h(px(43.)).justify_center();
        let secondary = |id: &'static str, name: &'static str| {
            wide(secondary_button(id, theme).text_size(px(13.)).child(name))
                .when(connecting, |button| button.opacity(0.52))
        };
        div()
            .id("onboarding")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(theme.sidebar)
            .child(
                div()
                    .mb(px(30.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(img("brand/icon.png").size(px(58.)))
                    .child(
                        div()
                            .pt(px(8.))
                            .font_family("Georgia")
                            .text_size(px(34.))
                            .text_color(theme.ink)
                            .child("Fluxmail"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(wide(primary_button(
                        "connect-gmail",
                        if connecting {
                            "Waiting for Google..."
                        } else {
                            "Connect Gmail"
                        },
                        connecting,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.connect_gmail(None, cx)),
                    )))
                    .child(secondary("connect-outlook", "Connect Outlook").when(
                        !connecting,
                        |button| {
                            button.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_account_setup(Provider::Outlook, None, window, cx)
                            }))
                        },
                    ))
                    .child(secondary("connect-imap", "Connect with IMAP").when(
                        !connecting,
                        |button| {
                            button.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_account_setup(Provider::Imap, None, window, cx)
                            }))
                        },
                    )),
            )
            .children(self.onboarding_error.clone().map(|error| {
                div()
                    .mt(px(12.))
                    .w(px(340.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(theme.danger)
                    .child(error)
            }))
            .into_any_element()
    }

    fn demo_account(&self, index: usize) -> Option<Account> {
        let account = self.bootstrap.as_ref()?.accounts.get(index).cloned();
        if account.is_none() {
            log::warn!("there is no account {index}");
        }
        account
    }

    /// Runs an account demo step.
    pub(super) fn demo_accounts(
        &mut self,
        step: crate::demo::Step,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::demo::Step;
        match step {
            Step::Connect(provider) => match Provider::from_name(&provider) {
                Some(provider) => self.open_account_setup(provider, None, window, cx),
                None => self.connect_gmail(None, cx),
            },
            Step::ReconnectAccount(index) => {
                if let Some(account) = self.demo_account(index) {
                    self.reconnect_account(&account, window, cx);
                }
            }
            Step::RemoveAccount(index) => {
                if let Some(account) = self.demo_account(index) {
                    self.remove_account(&account, window, cx);
                }
            }
            Step::SetupField(name, text) => match &self.account_setup {
                Some(setup) => setup
                    .dialog
                    .update(cx, |dialog, cx| dialog.demo_field(name, &text, window, cx)),
                None => log::warn!("no account setup dialog is open"),
            },
            Step::SetupClick(name) => match &self.account_setup {
                Some(setup) => setup
                    .dialog
                    .update(cx, |dialog, cx| dialog.demo_click(&name, window, cx)),
                None => log::warn!("no account setup dialog is open"),
            },
            Step::DumpAccounts => {
                let accounts: Vec<String> = self
                    .bootstrap
                    .iter()
                    .flat_map(|bootstrap| &bootstrap.accounts)
                    .map(|account| format!("{} ({})", account.email, account.provider))
                    .collect();
                log::info!(
                    "accounts [{}], onboarding {}, connecting {}, error {:?}, settings {}",
                    accounts.join(", "),
                    self.onboarding(),
                    self.connecting,
                    self.onboarding_error.as_ref().map(SharedString::to_string),
                    self.settings_open(),
                );
                match &self.account_setup {
                    Some(setup) => log::info!("setup {}", setup.dialog.read(cx).demo_summary(cx)),
                    None => log::info!("no account setup dialog"),
                }
            }
            _ => {}
        }
    }
}
